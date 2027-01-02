//! Hampa: browser Windows ringan, shell Rust native (Win32) +
//! WebView2 hanya untuk isi situs. Beranda dan toolbar native,
//! jadi membuka Hampa tidak menyalakan grup proses mesin web.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod native;

#[cfg(not(windows))]
fn main() {
    println!("Hampa adalah aplikasi Windows (WebView2). Build: cargo xwin build --release --target x86_64-pc-windows-msvc");
}

#[cfg(windows)]
fn main() {
    if let Some(what) = hampa::logic::cli_exit(std::env::args()) {
        // Subsistem GUI tidak punya konsol: tempel ke
        // konsol pemanggil supaya --version terlihat di
        // terminal/CI, lalu keluar tanpa membuat jendela.
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
        if what == "version" {
            println!("hampa {}", env!("CARGO_PKG_VERSION"));
        } else {
            println!("Hampa {} — browser Windows ringan (Rust)", env!("CARGO_PKG_VERSION"));
            println!("Pakai: hampa [https://alamat]  |  hampa --version  |  hampa --help");
        }
        return;
    }
    app::run();
}

#[cfg(windows)]
mod app {
    use crate::native::{
        self, Action, Panel, QrSnap, Snap, SuggestionSnap, TabSnap, CHROME_H,
    };
    use hampa::logic::*;
    use hampa::store::*;
    use serde_json::Value;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tao::dpi::{LogicalPosition, LogicalSize};
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
    use tao::platform::windows::WindowExtWindows;
    use tao::window::WindowBuilder;
    use wry::{
        MemoryUsageLevel, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder,
        WebViewBuilderExtWindows, WebViewExtWindows,
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Normal,
        Private,
        SekaliPakai,
    }
    impl Kind {
        fn from_str(s: &str) -> Kind {
            match s {
                "private" => Kind::Private,
                "sekali-pakai" => Kind::SekaliPakai,
                _ => Kind::Normal,
            }
        }
        fn as_str(&self) -> &'static str {
            match self {
                Kind::Normal => "normal",
                Kind::Private => "private",
                Kind::SekaliPakai => "sekali-pakai",
            }
        }
    }

    /// Keadaan adblock satu tab, dipegang bersama Tab
    /// dan closure handler webview-nya: host halaman
    /// yang sedang tampil (diperbarui handler navigasi
    /// tiap dokumen baru, buat memeriksa pengecualian
    /// per situs tanpa membaca store dari handler) dan
    /// jumlah permintaan yang benar-benar diblokir
    /// interceptor pada dokumen itu (reset tiap
    /// navigasi dokumen baru). Memori saja, tidak
    /// masuk sesi/riwayat/disk, termasuk tab privat.
    #[derive(Clone)]
    struct TabAdblock {
        host: std::rc::Rc<std::cell::RefCell<String>>,
        blocked: std::rc::Rc<std::cell::Cell<u64>>,
        /// Izin satu kali buat dokumen tujuan domain
        /// terblokir yang dibuka dari situs dikecualikan
        /// (klik tautan/popup): handler navigasi
        /// meloloskannya berdasar situs sumber, lalu
        /// interceptor dokumennya sendiri tidak boleh
        /// memblokir ulang sesudah host tab berpindah ke
        /// tujuan. Interceptor menghabiskan izin ini
        /// pada permintaan dokumen pertama host itu;
        /// subresource dan iframe berikutnya tetap
        /// dinilai biasa. Navigasi lain menghapusnya.
        allow_first_document:
            std::rc::Rc<std::cell::RefCell<Option<String>>>,
        /// Tab benar-benar sudah mendarat di host-nya
        /// lewat navigasi yang lolos, bukan host awal
        /// tab baru/duplikat/bangun tidur yang baru
        /// disiapkan make_view. Reload/navigasi sesitus
        /// di halaman domain terblokir hanya boleh
        /// berdasar tanda ini.
        landed: std::rc::Rc<std::cell::Cell<bool>>,
        /// Host tujuan navigasi yang lolos handler
        /// NavigationStarting tapi dokumennya belum
        /// commit. Host/penghitung/landed baru berpindah
        /// saat ContentLoading (dokumen tampil), bukan
        /// saat navigasi baru mulai: navigasi yang gagal
        /// atau dibatalkan tidak mengubah keadaan
        /// halaman yang masih tampil, dan pengecualian
        /// subresource halaman lama tidak dinilai dari
        /// host tujuan selama muatan berjalan.
        /// (host tujuan, penghitung blokir saat navigasi
        /// mulai): commit mengurangkan snapshot itu
        /// supaya blokir awal dokumen baru sebelum commit
        /// tidak ikut terhapus reset.
        pending_host:
            std::rc::Rc<std::cell::RefCell<Option<(String, u64)>>>,
    }
    impl TabAdblock {
        fn new(url: &str) -> TabAdblock {
            TabAdblock {
                host: std::rc::Rc::new(std::cell::RefCell::new(
                    host_of(url).unwrap_or_default(),
                )),
                blocked: std::rc::Rc::new(std::cell::Cell::new(0)),
                allow_first_document:
                    std::rc::Rc::new(std::cell::RefCell::new(None)),
                landed: std::rc::Rc::new(std::cell::Cell::new(false)),
                pending_host:
                    std::rc::Rc::new(std::cell::RefCell::new(None)),
            }
        }
    }

    struct Tab {
        id: u64,
        kind: Kind,
        title: String,
        url: String,
        view: Option<WebView>,
        ctx: Option<WebContext>,
        data_dir: Option<PathBuf>,
        created: u64,
        /// Snapshot durasi hitung mundur tab sekali pakai
        /// (menit) dari pengaturan saat tab dibuat (Hodr):
        /// mengubah pengaturan global sesudahnya hanya
        /// memengaruhi tab sekali pakai berikutnya, bukan
        /// tab yang sudah berjalan. Jenis lain tidak
        /// memakainya. Memori saja, tidak tersimpan.
        sekali_minutes: u64,
        last_active: Instant,
        zoom: f64,
        skip_history_once: bool,
        pinned: bool,
        /// Nama grup tab bernama; hanya tab normal bukan
        /// beranda tidak tersemat yang boleh bergrup.
        group: Option<String>,
        /// Niat bisu melekat ke tab, bukan halaman: navigasi,
        /// tidur-bangun, dan media baru tetap bisu sampai
        /// user membunyikan lagi (masukan Athena/Hel).
        muted: bool,
        /// Halaman lagi bekerja (form kotor/media main): tab
        /// seperti ini tidak pernah ditidurkan berdasar waktu,
        /// cuma di-suspend, biar tidak ada yang berkurang.
        busy: bool,
        loading: bool,
        crashed: bool,
        /// Posisi scroll terakhir, dipulihkan saat tab bangun.
        scroll_y: f64,
        restore_scroll: bool,
        /// Favicon 16x16 siap gambar + origin-nya, memori saja:
        /// tidak masuk sesi/riwayat/disk, tab tidur tetap
        /// membawanya, tutup tab ikut dibuang.
        favicon: Option<FaviconPixels>,
        favicon_origin: Option<String>,
        /// Watermark token favicon: hasil GetFavicon dengan
        /// token <= ini basi (navigasi beda origin menaikkannya).
        favicon_watermark: u64,
        /// Host halaman tampil + penghitung blokir
        /// dokumen ini, bersama handler webview tab ini.
        adblock: TabAdblock,
    }

    /// Tab normal yang baru ditutup, buat Ctrl+Shift+T.
    /// Hidup di memori sesi saja, tidak ke disk.
    struct ClosedTab {
        title: String,
        url: String,
        zoom: f64,
        index: usize,
        muted: bool,
        group: Option<String>,
    }

    /// Grup bernama yang ditutup utuh, buat menu Pulihkan
    /// grup tertutup. Memori sesi saja seperti ClosedTab:
    /// tidak ke disk, restart mengosongkan (Bastet/Pangu).
    struct ClosedGroup {
        name: String,
        tabs: Vec<ClosedTab>,
        index: usize,
        active_offset: usize,
    }

    /// Satu baris panel Unduhan. State: jalan/jeda/selesai/
    /// gagal/dibatalkan. Byte dan can_resume dibaca dari operation
    /// WebView2-nya tiap sync selama jalan/jeda; selesai
    /// yang berkasnya hilang ditandai missing (label berkas
    /// tidak ditemukan). Entri privat/Sekali Pakai terminal
    /// (selesai, gagal, dibatalkan) tinggal hanya selama
    /// sesi privatnya hidup supaya berkas selesai bisa
    /// dibuka dan yang gagal bisa dicoba lagi; path dan
    /// URL-nya hanya di memori dan entri hilang saat sesi
    /// itu ditutup, tanpa pemulihan sesudah restart.
    #[derive(Clone)]
    struct Download {
        name: String,
        path: String,
        url: String,
        kind: Kind,
        /// Tab asal unduhan: coba lagi Sekali Pakai hanya
        /// lewat tab persis ini (konteksnya sendiri),
        /// privat lewat tab privat mana pun yang hidup
        /// (konteks incognito bersama).
        tab_id: u64,
        state: String,
        received: i64,
        total: i64,
        can_resume: bool,
        missing: bool,
        /// Berapa kali entri ini sudah dicoba lagi dan
        /// unduhan barunya benar-benar mulai.
        retries: u32,
        /// Coba lagi diklik dan unduhan barunya belum
        /// mulai: kunci klik dobel per entri, kedaluwarsa
        /// beberapa detik jadi label gagal memulai.
        retry_pending: Option<Instant>,
        /// Tracker kecepatan/ETA panel (memori sesi saja,
        /// disampel hanya saat panel Unduhan terbuka).
        speed: DownloadSpeed,
    }

    /// Operation unduhan hidup buat jeda/lanjutkan/batalkan, kunci
    /// path hasil, urut masuk supaya yang tertua gampang
    /// dilepas lewat batas MAX_DOWNLOAD_OPERATIONS. Dipegang
    /// bersama App dan handler DownloadStarting kedua; hanya
    /// selama aktif/jeda, dilepas saat terminal terbaca.
    type DownloadOps = std::rc::Rc<
        std::cell::RefCell<
            Vec<(
                String,
                webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation,
            )>,
        >,
    >;

    /// Satu permintaan izin situs yang menunggu jawaban
    /// user: args + deferral host dipegang sampai panel
    /// pertanyaan dijawab/ditutup, tabnya navigasi,
    /// tidur, atau tertutup (semuanya tolak sekali).
    struct PendingPermission {
        tab: u64,
        origin: String,
        kind: SitePermissionKind,
        normal: bool,
        args: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2PermissionRequestedEventArgs,
        deferral: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Deferral,
    }

    /// Keadaan izin situs bersama App dan handler
    /// PermissionRequested tiap webview: cermin
    /// keputusan tersimpan profil aktif (handler tab
    /// normal membacanya tanpa menyentuh store; tab
    /// privat/Sekali Pakai tidak pernah membacanya)
    /// dan antrean pertanyaan yang menunggu user.
    /// SavesInProfile host selalu dimatikan, jadi
    /// WebView2 tidak menyimpan keputusan sendiri di
    /// profilnya; satu-satunya simpanan settings.json
    /// profil aktif lewat App.
    struct PermissionSharedInner {
        decisions: Vec<(String, SitePermissionKind, bool)>,
        pending: Vec<PendingPermission>,
        next_token: u64,
    }
    type PermissionShared = std::rc::Rc<std::cell::RefCell<PermissionSharedInner>>;

    /// Batas pertanyaan izin menunggu sekaligus;
    /// permintaan selebihnya ditolak tanpa dialog
    /// supaya halaman tidak bisa membanjiri panel.
    const MAX_PENDING_PERMISSIONS: usize = 8;

    /// Selesaikan satu permintaan izin tertunda:
    /// tetapkan keadaan lalu selesaikan deferral host.
    fn complete_permission(pending: PendingPermission, allow: bool) {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PERMISSION_STATE_ALLOW, COREWEBVIEW2_PERMISSION_STATE_DENY,
        };
        unsafe {
            let _ = pending.args.SetState(if allow {
                COREWEBVIEW2_PERMISSION_STATE_ALLOW
            } else {
                COREWEBVIEW2_PERMISSION_STATE_DENY
            });
            let _ = pending.deferral.Complete();
        }
    }

    /// Satu job simpan PDF yang sedang jalan (maks satu
    /// pada satu waktu): dicetak ke berkas sementara di
    /// folder tujuan lalu dipindah atomik ke target
    /// sesudah handler host selesai dan ukurannya di atas
    /// nol. Gagal/timeout/tab ditutup/navigasi membuang
    /// berkas sementara; berkas lama di target tidak
    /// pernah dirusak percobaan yang gagal. Memori saja,
    /// tidak masuk riwayat/sesi/log, termasuk tab privat
    /// dan Sekali Pakai.
    struct PdfJob {
        token: u64,
        tab_id: u64,
        url: String,
        target: PathBuf,
        temp: PathBuf,
        started: Instant,
    }

    /// Satu job tangkapan layar PNG yang sedang jalan
    /// (maks satu pada satu waktu), pola PdfJob: hasil
    /// CapturePreview viewport terlihat ditulis ke berkas
    /// sementara di folder tujuan lalu dipindah atomik ke
    /// target sesudah handler host selesai, tanda tangan
    /// PNG cocok, dan ukurannya di atas nol. Gagal/
    /// timeout/tab ditutup/navigasi membuang berkas
    /// sementara; berkas lama di target tidak pernah
    /// dirusak percobaan yang gagal. Memori saja, tidak
    /// masuk riwayat/unduhan/sesi/log/store, termasuk tab
    /// privat dan Sekali Pakai.
    struct ScreenshotJob {
        token: u64,
        tab_id: u64,
        url: String,
        target: PathBuf,
        temp: PathBuf,
        started: Instant,
    }

    enum UserEvent {
        Wake,
        /// (id tab pengirim dari closure host, badan pesan).
        /// Id di dalam payload tidak pernah dipercaya.
        Ipc(u64, String),
        /// Navigasi tingkat atas mulai: (id tab, url,
        /// dokumen baru?). Dokumen baru mereset busy;
        /// rute SPA sedokumen tidak, karena form/media
        /// dokumen yang sama masih hidup.
        Nav(u64, String, bool),
        /// SourceChanged/HistoryChanged WebView2: (id
        /// tab, Source sekarang, dokumen baru?). Rute
        /// pushState/hash sedokumen datang dari sini,
        /// bukan dari handler navigasi.
        SourceChanged(u64, String, bool),
        /// Navigasi tingkat atas ditolak handler: (id
        /// tab, karena adblock?). Alamat tab tidak
        /// berubah; penerima hanya toast tanpa URL.
        NavBlocked(u64, bool),
        Title(u64, String),
        Loaded(u64, String),
        /// Hasil GetFavicon: (tab, token, origin saat meminta,
        /// piksel 16x16; None = rusak/ditolak, penanda netral).
        Favicon(u64, u64, String, Option<FaviconPixels>),
        /// Jendela baru dari halaman (target=_blank/
        /// window.open): (url, jenis tab sumber, id tab
        /// sumber). Jenis ditangkap handler webview tab
        /// sumbernya saat event dibuat (Freya), bukan
        /// dibaca ulang saat event diproses, jadi anak
        /// tab privat/sekali pakai tetap sejenis walau
        /// tab sumbernya sudah ditutup di antaranya dan
        /// tidak bocor ke riwayat/cookie profil normal.
        NewWindow(String, Kind, u64, bool, u64),
        /// Proses WebView2 gagal: (id tab, kode jenis
        /// COREWEBVIEW2_PROCESS_FAILED_KIND, exit code).
        /// Tanpa URL/judul, aman masuk log lokal.
        ProcessFailed(u64, i32, i32),
        ZoomChanged(u64, f64),
        /// (nama, path hasil, url, jenis tab, id tab):
        /// jenis dan id ikut supaya unduhan privat/Sekali
        /// Pakai bisa dihapus dari panel saat selesai dan
        /// coba lagi gagal/dibatalkan jalan di sesi yang
        /// sama, bukan sesi lain.
        DownloadStarted(String, String, String, Kind, u64),
        DownloadDone(String, Option<String>, bool, Kind),
        /// Hasil GetCookies CookieManager host: (token, id
        /// tab, URL saat meminta, Some((total, baris tampil
        /// maks 50, kunci hapus)) atau None gagal). Nilai
        /// cookie tidak pernah ikut.
        SiteCookies(
            u64,
            u64,
            String,
            Option<(usize, Vec<CookieInfo>, Vec<(String, String, String)>)>,
        ),
        /// Error sertifikat dari host: (id tab, URI
        /// permintaan, kode kategori). Memori saja.
        CertError(u64, String, i32),
        /// Permintaan izin situs menunggu jawaban user:
        /// token antrean di PermissionShared. Panel
        /// pertanyaan dibuka penerima; keputusan dan
        /// deferral-nya tetap di antrean bersama.
        PermissionAsk(u64),
        /// Hasil PrintToPdf host: (token job, sukses,
        /// path berkas sementara). Token basi (job sudah
        /// dibatalkan timeout/tab ditutup/navigasi) hanya
        /// membersihkan berkas sementaranya, tanpa label.
        PdfDone(u64, bool, String),
        /// Hasil CapturePreview host: (token job, sukses,
        /// path berkas sementara). Token basi (job sudah
        /// dibatalkan timeout/tab ditutup/navigasi) hanya
        /// membersihkan berkas sementaranya, tanpa label.
        ScreenshotDone(u64, bool, String),
    }

    /// Keadaan daftar cookie panel info keamanan.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SiteInfoState {
        Loading,
        Ready,
        Unavailable,
    }

    fn now_unix() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn app_dir() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Hampa")
    }
    /// Profil aktif proses ini, dikunci sekali saat
    /// mulai. Mengganti profil di Pengaturan hanya
    /// menulis profile.txt buat buka ulang berikutnya;
    /// folder store/WebView2/wallpaper sesi berjalan
    /// tidak boleh ikut berpindah di tengah jalan
    /// (wallpaper tersalin ke profil salah, WebView2
    /// lahir di profil berikutnya).
    static ACTIVE_PROFILE: std::sync::OnceLock<String> =
        std::sync::OnceLock::new();
    fn profile_name() -> String {
        ACTIVE_PROFILE
            .get_or_init(|| {
                let name =
                    std::fs::read_to_string(app_dir().join("profile.txt"))
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                if PROFILES.contains(&name.as_str()) {
                    name
                } else {
                    "Utama".into()
                }
            })
            .clone()
    }
    fn profile_store_dir() -> PathBuf {
        let name = profile_name();
        if name == "Utama" {
            app_dir()
        } else {
            app_dir().join("profiles").join(profile_slug(&name))
        }
    }
    fn profile_local_dir() -> PathBuf {
        let name = profile_name();
        if name == "Utama" {
            local_dir()
        } else {
            local_dir().join("profiles").join(profile_slug(&name))
        }
    }
    fn local_dir() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Hampa")
    }

    /// Satu pintu debug.log: selalu append, tidak pernah
    /// menimpa log crash/panic sebelumnya. Pemanggil
    /// wajib hanya mengirim teks tanpa URL utuh (alamat
    /// lewat log_safe_url: maksimal skema+host).
    fn append_debug_log(line: &str) {
        use std::io::Write;
        let dir = local_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("debug.log"))
        {
            let _ = writeln!(f, "{line}");
        }
    }
    /// Waktu mulai proses ini sendiri sebagai FILETIME
    /// pembuatan proses, dibaca sekali lalu disimpan. Nol bila
    /// tidak terbaca: penanda kepemilikan tidak ditulis dan
    /// folder sekali pakai instans ini mengikuti aturan lama
    /// 24 jam, bukan ditebak.
    fn own_process_started() -> u64 {
        static STARTED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        *STARTED.get_or_init(|| unsafe {
            use windows_sys::Win32::Foundation::FILETIME;
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
            let mut creation: FILETIME = std::mem::zeroed();
            let mut exit: FILETIME = std::mem::zeroed();
            let mut kernel: FILETIME = std::mem::zeroed();
            let mut user: FILETIME = std::mem::zeroed();
            if GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            ) == 0
            {
                return 0;
            }
            ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64
        })
    }

    /// Identitas instans acak buat penanda kepemilikan folder
    /// sekali pakai, dibuat sekali per proses. Ini pembeda
    /// instans, bukan rahasia: yang membuktikan kepemilikan
    /// adalah pasangan nomor proses + waktu mulai proses di
    /// penanda yang sama.
    fn own_instance_id() -> &'static str {
        static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        INSTANCE.get_or_init(|| {
            fn mix(mut x: u64) -> u64 {
                x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
                x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                x ^ (x >> 31)
            }
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            let seed = mix(
                (std::process::id() as u64) ^ own_process_started().rotate_left(17) ^ nanos,
            );
            format!("{:016x}{:016x}", seed, mix(seed ^ nanos.rotate_left(31)))
        })
    }

    /// Keadaan proses pemilik penanda folder sekali pakai
    /// instans lain. Pemilik terbukti mati bila nomor prosesnya
    /// sudah tidak ada, prosesnya sudah keluar, atau nomor
    /// proses itu sekarang dipakai proses lain dengan waktu
    /// mulai berbeda. Semua kegagalan pemeriksaan lain berarti
    /// tidak bisa dipastikan dan foldernya ditahan.
    fn disposable_owner_state(marker: &DisposableOwnerMarker) -> DisposableOwnerState {
        use windows_sys::Win32::Foundation::{
            CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, FILETIME, STILL_ACTIVE,
        };
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, marker.pid);
            if handle.is_null() {
                // Nomor proses yang tidak ada sama sekali
                // ditolak ERROR_INVALID_PARAMETER; penolakan
                // lain (mis. akses ditolak) berarti prosesnya
                // mungkin ada, jadi jangan disimpulkan mati.
                return if GetLastError() == ERROR_INVALID_PARAMETER {
                    DisposableOwnerState::Dead
                } else {
                    DisposableOwnerState::Unknown
                };
            }
            let mut creation: FILETIME = std::mem::zeroed();
            let mut exit: FILETIME = std::mem::zeroed();
            let mut kernel: FILETIME = std::mem::zeroed();
            let mut user: FILETIME = std::mem::zeroed();
            let times_ok =
                GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) != 0;
            let mut exit_code: u32 = 0;
            let exit_ok = GetExitCodeProcess(handle, &mut exit_code) != 0;
            CloseHandle(handle);
            if !times_ok || !exit_ok {
                return DisposableOwnerState::Unknown;
            }
            if exit_code != STILL_ACTIVE as u32 {
                return DisposableOwnerState::Dead;
            }
            let started =
                ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64;
            if started != marker.process_started {
                DisposableOwnerState::Dead
            } else {
                DisposableOwnerState::Alive
            }
        }
    }

    /// Baca penanda kepemilikan di satu folder sekali pakai.
    /// Penanda yang bukan berkas biasa, terlalu besar, tidak
    /// terbaca, atau isinya tidak persis bentuk yang sah
    /// diperlakukan rusak, bukan bukti pemilik mati.
    fn read_disposable_owner_marker(
        dir: &Path,
    ) -> (DisposableMarkerState, Option<DisposableOwnerMarker>) {
        let path = dir.join(DISPOSABLE_OWNER_MARKER_FILE);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return (DisposableMarkerState::Missing, None);
        };
        if !meta.is_file() || meta.len() > DISPOSABLE_OWNER_MARKER_MAX_BYTES {
            return (DisposableMarkerState::Corrupt, None);
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            return (DisposableMarkerState::Corrupt, None);
        };
        match parse_disposable_owner_marker(&text) {
            Some(marker) => {
                let state = if marker.pid == std::process::id()
                    && marker.process_started == own_process_started()
                {
                    DisposableMarkerState::Own
                } else {
                    DisposableMarkerState::Foreign
                };
                (state, Some(marker))
            }
            None => (DisposableMarkerState::Corrupt, None),
        }
    }

    /// Tulis penanda kepemilikan instans ini ke folder sekali
    /// pakai yang baru dibuat, lewat berkas sementara lalu
    /// diganti nama, sebelum folder dipakai mesin web.
    /// Kegagalan menulis tidak menggagalkan tab: foldernya
    /// tanpa penanda dan mengikuti aturan lama 24 jam.
    fn write_disposable_owner_marker(dir: &Path) {
        use std::io::Write;
        let marker = DisposableOwnerMarker {
            instance: own_instance_id().to_string(),
            pid: std::process::id(),
            process_started: own_process_started(),
        };
        if marker.process_started == 0 {
            return;
        }
        let tmp = dir.join(format!(".hampa-owner.tmp-{}", marker.pid));
        let _ = std::fs::remove_file(&tmp);
        let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        else {
            return;
        };
        if file
            .write_all(format_disposable_owner_marker(&marker).as_bytes())
            .is_err()
        {
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        drop(file);
        let dest = dir.join(DISPOSABLE_OWNER_MARKER_FILE);
        let _ = std::fs::remove_file(&dest);
        if std::fs::rename(&tmp, &dest).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Ambil folder data buat satu tab sekali pakai. Folder
    /// yang sudah ada hanya dipakai ulang bila penandanya milik
    /// instans ini sendiri; folder milik instans lain (hidup,
    /// mati, atau tidak bisa dipastikan), folder lama tanpa
    /// penanda, dan symlink tidak pernah dipakai bersama,
    /// melainkan dilewati ke nama berikutnya, jadi dua instans
    /// dengan nomor tab yang sama tidak berbagi folder dan tab
    /// baru tidak mewarisi isi folder yatim. Tab tidur yang
    /// bangun memakai ulang foldernya sendiri lewat `reuse`.
    fn claim_disposable_folder(id: u64, reuse: Option<PathBuf>) -> PathBuf {
        let root = profile_local_dir();
        let _ = std::fs::create_dir_all(&root);
        if let Some(dir) = reuse {
            let name_ok = dir
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_disposable_folder_name);
            let not_symlink = std::fs::symlink_metadata(&dir)
                .map(|meta| !meta.file_type().is_symlink())
                .unwrap_or(true);
            if name_ok && not_symlink && dir.parent() == Some(root.as_path()) {
                let _ = std::fs::create_dir_all(&dir);
                if read_disposable_owner_marker(&dir).0 != DisposableMarkerState::Own {
                    write_disposable_owner_marker(&dir);
                }
                return dir;
            }
        }
        for offset in 0..100u64 {
            let Some(candidate) = id.checked_add(offset) else {
                break;
            };
            if candidate > 9_999_999_999 {
                break;
            }
            let dir = root.join(format!("sekali-pakai-{candidate}"));
            match std::fs::symlink_metadata(&dir) {
                Err(_) => {
                    // Nama bebas: buat foldernya secara atomik.
                    // Instans lain yang menang lomba membuat
                    // create_dir gagal dan nama berikutnya dicoba.
                    if std::fs::create_dir(&dir).is_ok() {
                        write_disposable_owner_marker(&dir);
                        return dir;
                    }
                }
                Ok(meta) => {
                    if meta.is_dir()
                        && !meta.file_type().is_symlink()
                        && read_disposable_owner_marker(&dir).0 == DisposableMarkerState::Own
                    {
                        return dir;
                    }
                }
            }
        }
        // Semua nama terdekat terisi: perilaku lama sebagai
        // jalan terakhir supaya tab tetap bisa dibuka.
        let dir = root.join(format!("sekali-pakai-{id}"));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// Nilai satu entri anak folder lokal profil buat sapuan
    /// folder yatim: nama, jenis, umur, penanda, dan keadaan
    /// proses pemiliknya dibaca segar dari disk.
    fn orphan_disposable_entry(root: &Path, name: &str) -> Option<OrphanDisposableEntry> {
        let path = root.join(name);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        let age_secs = meta
            .modified()
            .ok()
            .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
            .map(|age| age.as_secs());
        let (marker, owner_marker) = if meta.is_dir() && !meta.file_type().is_symlink() {
            read_disposable_owner_marker(&path)
        } else {
            (DisposableMarkerState::Missing, None)
        };
        let owner = match (&owner_marker, marker) {
            (Some(owner_marker), DisposableMarkerState::Foreign) => {
                disposable_owner_state(owner_marker)
            }
            _ => DisposableOwnerState::Unknown,
        };
        Some(OrphanDisposableEntry {
            name: name.to_string(),
            is_dir: meta.is_dir(),
            is_symlink: meta.file_type().is_symlink(),
            age_secs,
            marker,
            owner,
        })
    }

    /// Sapuan folder yatim tab sekali pakai profil aktif,
    /// sekali saat mulai sebelum sesi dipulihkan: hanya anak
    /// langsung folder lokal profil bernama persis pola
    /// sekali-pakai-<id>, bukan symlink/junction, maks 20
    /// folder tertua dulu. Folder berpenanda yang pemiliknya
    /// terbukti mati dibuang segera; pemilik hidup atau tidak
    /// bisa dipastikan ditahan berapa pun umurnya; folder tanpa
    /// penanda atau penandanya rusak tetap masa tenggang 24
    /// jam. Diam-diam tanpa pemberitahuan, dialog, jendela,
    /// proses, atau renderer baru; kegagalan satu folder
    /// diabaikan, tidak menghentikan sisanya dan tidak
    /// menggagalkan mulai, lalu dicoba lagi mulai berikutnya.
    fn sweep_orphan_disposable_folders() {
        let root = profile_local_dir();
        let Ok(entries) = std::fs::read_dir(&root) else {
            return;
        };
        let mut candidates: Vec<OrphanDisposableEntry> = Vec::new();
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !is_disposable_folder_name(&name) {
                continue;
            }
            if let Some(candidate) = orphan_disposable_entry(&root, &name) {
                candidates.push(candidate);
            }
        }
        for name in select_orphan_disposable_folders(&candidates) {
            // Periksa ulang segar tepat sebelum hapus: entri
            // bisa berubah sejak pemindaian, dan folder yang
            // berubah jadi symlink, milik instans hidup, atau
            // folder muda tanpa penanda tidak boleh dihapus.
            let Some(fresh) = orphan_disposable_entry(&root, &name) else {
                continue;
            };
            if orphan_disposable_folder_eligible(&fresh) {
                let path = root.join(&name);
                let (_, marker) = read_disposable_owner_marker(&path);
                if std::fs::remove_dir_all(&path).is_err() && path.is_dir() {
                    // Penghapusan sebagian bisa ikut membuang
                    // penandanya sementara isinya masih terkunci
                    // proses sisa; tulis penanda pemilik mati itu
                    // kembali supaya mulai berikutnya mencoba
                    // lagi segera, bukan menunggu masa tenggang.
                    if let Some(marker) = marker {
                        let marker_path = path.join(DISPOSABLE_OWNER_MARKER_FILE);
                        if !marker_path.exists() {
                            let _ = std::fs::write(
                                &marker_path,
                                format_disposable_owner_marker(&marker),
                            );
                        }
                    }
                }
            }
        }
    }
    fn downloads_dir() -> PathBuf {
        let base = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Downloads")
    }

    /// RAM privat proses sendiri + turunan WebView2-nya saja, MB.
    fn ram_mb() -> Option<u64> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let me = GetCurrentProcessId();
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
                // Snapshot gagal: tidak tahu, bukan nol.
                // Pemanggil mempertahankan angka terakhir
                // supaya tekanan RAM tidak hilang diam-diam.
                return None;
            }
            let mut procs: Vec<(u32, u32)> = Vec::new();
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    procs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            let mut total: u64 = 0;
            for pid in descendant_pids(&procs, me) {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !h.is_null() {
                    let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
                    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                    if GetProcessMemoryInfo(
                        h,
                        &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX
                            as *mut PROCESS_MEMORY_COUNTERS,
                        counters.cb,
                    ) != 0
                    {
                        total += counters.PrivateUsage as u64;
                    }
                    CloseHandle(h);
                }
            }
            Some(total / (1024 * 1024))
        }
    }

    /// Token acak 64-bit dari kunci RandomState proses
    /// (diambil dari OS) dicampur waktu, pid, dan nomor
    /// urut pemanggil. Tidak pernah nol, tidak bisa
    /// ditebak halaman dari token sebelumnya.
    fn ipc_random_token(seq: u64) -> u64 {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mut h = RandomState::new().build_hasher();
        h.write_u64(seq);
        h.write_u64(nanos);
        h.write_u32(std::process::id());
        let v = h.finish();
        if v == 0 { 1 } else { v }
    }

    /// Shortcut halaman. Ctrl+T/W/L persis tanpa Alt/Meta
    /// dan tanpa repeat: AltGr di layout Windows terbaca
    /// Ctrl+Alt (karakter khusus, bukan perintah tab), dan
    /// menahan tombol tidak boleh membuka/menutup tab
    /// beruntun. Jalur native shortcut_for sama persis.
    fn shortcut_script(id: u64, token: u64) -> String {
        format!(
            r#"(function(){{if(window.__hampaKeys)return;window.__hampaKeys=1;
document.addEventListener('keydown',function(e){{if(!e.isTrusted)return;var k=(e.key||'').toLowerCase();var c=null;var t=e.target;var ed=t&&(t.tagName==='INPUT'||t.tagName==='TEXTAREA'||t.tagName==='SELECT'||t.isContentEditable);
var sel=false;try{{if(ed){{if(typeof t.selectionStart==='number'&&typeof t.selectionEnd==='number')sel=t.selectionStart!==t.selectionEnd;else{{var gs=window.getSelection&&window.getSelection();sel=!!(gs&&gs.toString());}}}}}}catch(_){{sel=false;}}
if(e.altKey&&!e.ctrlKey&&!e.shiftKey&&!e.metaKey&&!(e.getModifierState&&e.getModifierState('AltGraph'))&&!ed&&(k==='arrowleft'||k==='arrowright'))c=k==='arrowleft'?'back':'forward';
else if(e.ctrlKey&&e.shiftKey&&!e.altKey&&!e.metaKey&&!e.repeat&&k==='a')c='tabSearch';else if(e.ctrlKey&&e.shiftKey&&k==='e')c='newSekaliPakai';else if(e.ctrlKey&&e.shiftKey&&k==='n')c='newPriv';
else if(e.ctrlKey&&e.shiftKey&&k==='t')c='reopen';else if(e.ctrlKey&&e.shiftKey&&k==='c'&&!sel)c='copyAddress';else if(e.ctrlKey&&e.shiftKey&&k==='v'&&!ed)c='pasteGo';else if(e.ctrlKey&&!e.shiftKey&&!e.altKey&&!e.metaKey&&k==='u'&&!ed)c='viewSource';else if(e.ctrlKey&&e.shiftKey&&k==='k')c='duplicate';else if(e.ctrlKey&&e.shiftKey&&k==='o')c='bookmarks';else if(e.ctrlKey&&e.shiftKey&&k==='d')c='bookmarkAll';else if(e.ctrlKey&&e.shiftKey&&k==='p')c='pin';else if(e.ctrlKey&&e.shiftKey&&k==='g')c='newGroup';else if(e.ctrlKey&&e.shiftKey&&k==='l')c='toggleCollapse';else if(e.ctrlKey&&e.shiftKey&&k==='pageup')c='moveLeft';else if(e.ctrlKey&&e.shiftKey&&k==='pagedown')c='moveRight';
else if(e.ctrlKey&&!e.shiftKey&&!e.altKey&&!e.metaKey&&k==='pageup')c='cyclePrev';else if(e.ctrlKey&&!e.shiftKey&&!e.altKey&&!e.metaKey&&k==='pagedown')c='cycle';
else if(e.ctrlKey&&e.shiftKey&&k==='r')c='hardReload';else if(e.ctrlKey&&k==='r')c='reload';else if(k==='f5')c=e.ctrlKey?'hardReload':'reload';
else if(e.ctrlKey&&!e.altKey&&!e.metaKey&&!e.repeat&&k==='t')c='new';else if(e.ctrlKey&&!e.altKey&&!e.metaKey&&!e.repeat&&k==='w')c='close';
else if(e.ctrlKey&&k==='tab')c=e.shiftKey?'cyclePrev':'cycle';
else if(e.ctrlKey&&!e.altKey&&!e.metaKey&&!e.repeat&&k==='l')c='addr';else if(e.ctrlKey&&k==='d')c='bookmark';
else if(e.ctrlKey&&k==='h')c='history';else if(e.ctrlKey&&k==='j')c='downloads';
else if(e.ctrlKey&&!e.shiftKey&&!e.altKey&&!e.metaKey&&k==='f')c='find';else if(e.ctrlKey&&k==='p')c='print';else if(e.ctrlKey&&k==='m')c='mute';
else if(e.ctrlKey&&!e.shiftKey&&!e.altKey&&!e.metaKey&&k>='1'&&k<='9')c='jump'+k;
else if(e.key==='Escape'&&document.readyState!=='complete'&&!document.fullscreenElement)c='stop';
else if(e.key==='F11')c='fullscreen';
if(c){{e.preventDefault();e.stopPropagation();
window.ipc.postMessage(JSON.stringify({{src:'tab',id:{id},tok:'{token}',cmd:'shortcut',action:c}}));}}
else if(e.ctrlKey&&e.shiftKey&&k==='c'&&sel){{try{{document.execCommand('copy');}}catch(_){{}}e.preventDefault();e.stopPropagation();}}}},true);
// Probe keutuhan tab: lapor form kotor/media main + posisi
// scroll, biar tab yang lagi bekerja tidak ditidurkan dan tab
// tidur bangun di posisi yang sama. Tidak mengubah halaman.
var busy=false,lastY=-1,timer=0;
function report(){{var y=window.scrollY||0;if(busy===report.b&&Math.abs(y-lastY)<2)return;report.b=busy;lastY=y;
window.ipc.postMessage(JSON.stringify({{src:'tab',id:{id},tok:'{token}',cmd:'state',busy:busy,scroll:y}}));}}
function setBusy(v){{if(busy!==v){{busy=v;report();}}}}
document.addEventListener('input',function(e){{var t=e.target;if(t&&(t.tagName==='INPUT'||t.tagName==='TEXTAREA'||t.isContentEditable))setBusy(true);}},true);
document.addEventListener('submit',function(){{setBusy(false);}},true);
document.addEventListener('play',function(){{setBusy(true);}},true);
document.addEventListener('pause',function(){{var m=document.querySelectorAll('video,audio'),any=false;for(var i=0;i<m.length;i++)if(!m[i].paused&&!m[i].ended)any=true;if(!any&&!document.querySelector('input:focus,textarea:focus'))setBusy(false);}},true);
window.addEventListener('scroll',function(){{if(timer)return;timer=setTimeout(function(){{timer=0;report();}},400);}},{{passive:true}});
// Gestur terakhir: klik/Enter di tautan asli atau bukan.
// Host memakainya buat membedakan klik tautan dari klik
// pemutar yang membuka popunder lintas situs. Hanya
// boolean, tanpa alamat/teks apa pun.
function gesture(e){{if(!e.isTrusted)return;var t=e.target;var link=false;
try{{link=!!(t&&t.closest&&t.closest('a[href]'));}}catch(_){{link=false;}}
window.ipc.postMessage(JSON.stringify({{src:'tab',id:{id},tok:'{token}',cmd:'gesture',link:link}}));}}
document.addEventListener('pointerdown',gesture,true);
document.addEventListener('keydown',function(e){{if(e.key==='Enter')gesture(e);}},true);
}})();"#
        )
    }

    fn suspend_view(view: &WebView, suspend: bool) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
        use webview2_com::TrySuspendCompletedHandler;
        use windows_core::Interface;
        if let Ok(wv3) = view.webview().cast::<ICoreWebView2_3>() {
            unsafe {
                if suspend {
                    let started = wv3.TrySuspend(&TrySuspendCompletedHandler::create(
                        Box::new(|_hr, _ok| Ok(())),
                    ));
                    if started.is_err() {
                        append_debug_log("TrySuspend ditolak host");
                    }
                } else {
                    let _ = wv3.Resume();
                }
            }
        }
    }

    /// Hard reload satu webview lewat DevTools Protocol
    /// Page.reload ignoreCache: cache dilewati buat muatan
    /// ini saja, cache situs lain utuh (Sigyn). True kalau
    /// perintah diterima WebView2.
    fn hard_reload_view(view: &WebView) -> bool {
        use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
        use windows_core::HSTRING;
        unsafe {
            view.webview()
                .CallDevToolsProtocolMethod(
                    &HSTRING::from("Page.reload"),
                    &HSTRING::from("{\"ignoreCache\":true}"),
                    &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                        |_hr, _hasil| Ok(()),
                    )),
                )
                .is_ok()
        }
    }

    /// Bisukan tab tingkat browser (ICoreWebView2_8::SetIsMuted):
    /// menutup media baru dan WebAudio, halaman tidak bisa
    /// membatalkannya (masukan Fenrir). Script halaman tidak
    /// dipakai buat ini karena media baru bisa lolos bunyi.
    fn apply_mute(view: &WebView, muted: bool) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
        use windows_core::Interface;
        if let Ok(wv8) = view.webview().cast::<ICoreWebView2_8>() {
            unsafe {
                let _ = wv8.SetIsMuted(muted);
            }
        }
    }

    /// Cetak satu webview yang sudah hidup ke berkas PDF
    /// lewat ICoreWebView2_7::PrintToPdf host: nol
    /// renderer/proses baru, tanpa unduh ulang. Header/
    /// footer dan background graphics dimatikan lewat
    /// print settings environment bila API-nya ada; bila
    /// settings tidak bisa dibuat, host memakai bawaannya.
    /// True hanya bila permintaan diterima host; hasil
    /// akhir datang lewat callback (sukses host).
    fn print_view_to_pdf(
        view: &WebView,
        path: &std::path::Path,
        done: impl FnOnce(bool) + 'static,
    ) -> bool {
        use std::os::windows::ffi::OsStrExt;
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2Environment6, ICoreWebView2PrintSettings, ICoreWebView2_2,
            ICoreWebView2_7,
        };
        use webview2_com::PrintToPdfCompletedHandler;
        use windows_core::{Interface, PCWSTR};
        let wv = view.webview();
        let Ok(wv7) = wv.cast::<ICoreWebView2_7>() else {
            return false;
        };
        let settings = unsafe {
            wv.cast::<ICoreWebView2_2>()
                .and_then(|w| w.Environment())
                .and_then(|env| env.cast::<ICoreWebView2Environment6>())
                .and_then(|env| env.CreatePrintSettings())
        }
        .ok();
        if let Some(settings) = &settings {
            unsafe {
                let _ = settings.SetShouldPrintHeaderAndFooter(false);
                let _ = settings.SetShouldPrintBackgrounds(false);
            }
        }
        let path_w: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let handler = PrintToPdfCompletedHandler::create(Box::new(move |code, ok| {
            done(code.is_ok() && ok);
            Ok(())
        }));
        unsafe {
            match &settings {
                Some(settings) => {
                    wv7.PrintToPdf(PCWSTR(path_w.as_ptr()), settings, &handler)
                }
                None => wv7.PrintToPdf(
                    PCWSTR(path_w.as_ptr()),
                    None::<&ICoreWebView2PrintSettings>,
                    &handler,
                ),
            }
            .is_ok()
        }
    }

    /// Salin stream hasil CapturePreview ke berkas
    /// sementara per potongan 64 KiB, jadi PNG utuh tidak
    /// digandakan di RAM shell (stream memori host yang
    /// memegangnya, dibebaskan sesudah handler selesai).
    /// Tanda tangan PNG wajib cocok di awal, ukuran total
    /// dibatasi SCREENSHOT_MAX_BYTES, dan berkas kosong
    /// atau stream rusak berarti gagal, bukan PNG setengah
    /// yang diklaim sukses.
    fn write_capture_stream(
        stream: &windows::Win32::System::Com::IStream,
        path: &std::path::Path,
    ) -> bool {
        use std::io::Write;
        use windows::Win32::System::Com::STREAM_SEEK_SET;
        unsafe {
            if stream.Seek(0, STREAM_SEEK_SET, None).is_err() {
                return false;
            }
        }
        let Ok(mut file) = std::fs::File::create(path) else {
            return false;
        };
        let mut buf = vec![0u8; 64 * 1024];
        let mut header: Vec<u8> = Vec::new();
        let mut total: u64 = 0;
        loop {
            let mut read = 0u32;
            let hr = unsafe {
                stream.Read(
                    buf.as_mut_ptr() as *mut core::ffi::c_void,
                    buf.len() as u32,
                    Some(&mut read),
                )
            };
            if hr.is_err() {
                return false;
            }
            if read == 0 {
                break;
            }
            let chunk = &buf[..read as usize];
            total += read as u64;
            if total > SCREENSHOT_MAX_BYTES {
                return false;
            }
            if header.len() < 8 {
                header.extend_from_slice(chunk);
                if header.len() < 8 {
                    continue;
                }
                if !screenshot_png_signature_ok(&header) {
                    return false;
                }
                if file.write_all(&header).is_err() {
                    return false;
                }
                header.clear();
                header.shrink_to_fit();
            } else if file.write_all(chunk).is_err() {
                return false;
            }
        }
        total >= 8 && file.sync_all().is_ok()
    }

    /// Tangkap bagian halaman yang terlihat di viewport
    /// satu webview yang sudah hidup sebagai PNG lewat
    /// ICoreWebView2::CapturePreview host: nol renderer/
    /// proses/fetch baru, tanpa unduh ulang, dan jujur
    /// bukan halaman penuh. Hasil host singgah di stream
    /// memori lalu disalin per potongan ke berkas
    /// sementara oleh handler. True hanya bila permintaan
    /// diterima host; hasil akhir datang lewat callback.
    fn capture_view_png(
        view: &WebView,
        path: &std::path::Path,
        done: impl FnOnce(bool) + 'static,
    ) -> bool {
        use webview2_com::CapturePreviewCompletedHandler;
        use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
        use windows::Win32::Foundation::HGLOBAL;
        use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
        // Stream memori yang tumbuh sendiri; HGLOBAL null
        // dan fDeleteOnRelease true, jadi stream yang
        // membebaskan memorinya sesudah handler selesai.
        let stream = unsafe {
            CreateStreamOnHGlobal(HGLOBAL(std::ptr::null_mut()), true)
        };
        let Ok(stream) = stream else {
            return false;
        };
        let stream_done = stream.clone();
        let path = path.to_path_buf();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |code| {
            let ok = code.is_ok() && write_capture_stream(&stream_done, &path);
            done(ok);
            Ok(())
        }));
        unsafe {
            view.webview()
                .CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                    &stream,
                    &handler,
                )
                .is_ok()
        }
    }

    /// Simpan kata sandi + isi otomatis formulir satu webview
    /// lewat ICoreWebView2Settings4 bawaan WebView2: penyimpanan
    /// profil WebView2 sendiri yang bekerja, Hampa tidak
    /// menyimpan kata sandi buatan sendiri dan tidak ada proses
    /// atau renderer baru. Pengaturan per webview, jadi tab
    /// privat/Sekali Pakai yang dipaksa mati tidak membalik
    /// sakelar profil. Mematikan menghentikan simpan dan isi
    /// otomatis berikutnya, termasuk di tab yang sudah hidup,
    /// tanpa menghapus yang sudah tersimpan. Nilai enabled
    /// selalu hasil password_autofill_enabled di logic.rs.
    fn apply_password_autofill(view: &WebView, enabled: bool) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings4;
        use windows_core::Interface;
        unsafe {
            if let Ok(settings) = view
                .webview()
                .Settings()
                .and_then(|s| s.cast::<ICoreWebView2Settings4>())
            {
                let _ = settings.SetIsPasswordAutosaveEnabled(enabled);
                let _ = settings.SetIsGeneralAutofillEnabled(enabled);
            }
        }
    }

    /// Token permintaan favicon monotonik global. Navigasi beda
    /// origin menaikkan watermark tab ke nilai sekarang, jadi
    /// hasil permintaan yang sedang terbang selalu basi.
    static FAVICON_SEQ: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);

    fn favicon_next_token() -> u64 {
        FAVICON_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }

    fn favicon_watermark_now() -> u64 {
        FAVICON_SEQ.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Baca stream favicon dengan hard cap: satu byte di atas
    /// batas saja sudah ditolak, sisanya tidak dibaca.
    fn read_favicon_stream(stream: &windows::Win32::System::Com::IStream) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; FAVICON_MAX_BYTES + 1];
        let mut total = 0usize;
        while total < buf.len() {
            let mut read = 0u32;
            let hr = unsafe {
                stream.Read(
                    buf[total..].as_mut_ptr() as *mut core::ffi::c_void,
                    (buf.len() - total) as u32,
                    Some(&mut read),
                )
            };
            if hr.is_err() || read == 0 {
                break;
            }
            total += read as usize;
        }
        if total == 0 || total > FAVICON_MAX_BYTES {
            return None;
        }
        buf.truncate(total);
        Some(buf)
    }

    /// Decode PNG (atau entri PNG di ICO) jadi 16x16 BGRA
    /// premultiplied lewat GDI+ bawaan Windows: nol crate
    /// gambar, nol proses baru. Gagal di langkah mana pun
    /// berarti penanda netral, bukan retry.
    fn decode_favicon(bytes: &[u8]) -> Option<FaviconPixels> {
        use windows::Win32::Foundation::HGLOBAL;
        use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
        use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
        use windows_core::Interface;
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let png: &[u8] = match validate_favicon_bytes(bytes)? {
            FaviconFormat::Png => bytes,
            FaviconFormat::Ico => favicon_ico_png_entry(bytes)?,
        };
        unsafe {
            // GDI+ dinyalakan sekali, tidak pernah dimatikan:
            // prosesnya sama dengan shell, umurnya sama.
            static GDIPLUS: std::sync::Once = std::sync::Once::new();
            GDIPLUS.call_once(|| {
                let input = GdiplusStartupInput {
                    GdiplusVersion: 1,
                    ..Default::default()
                };
                let mut token = 0usize;
                let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());
            });
            let hglobal: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, png.len()).ok()?;
            let dst = GlobalLock(hglobal);
            if dst.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(png.as_ptr(), dst as *mut u8, png.len());
            let _ = GlobalUnlock(hglobal);
            // fDeleteOnRelease: stream yang membebaskan HGLOBAL;
            // gagal buat stream, HGLOBAL masih milik kita.
            let stream = match CreateStreamOnHGlobal(hglobal, true) {
                std::result::Result::Ok(s) => s,
                std::result::Result::Err(_) => {
                    let _ = windows::Win32::Foundation::GlobalFree(Some(hglobal));
                    return None;
                }
            };
            let mut bitmap: *mut GpBitmap = std::ptr::null_mut();
            if GdipCreateBitmapFromStream(stream.as_raw(), &mut bitmap) != Ok || bitmap.is_null() {
                return None;
            }
            let result = (|| {
                let (mut w, mut h) = (0u32, 0u32);
                if GdipGetImageWidth(bitmap as *mut GpImage, &mut w) != Ok
                    || GdipGetImageHeight(bitmap as *mut GpImage, &mut h) != Ok
                    || w == 0
                    || h == 0
                    || w > FAVICON_MAX_DIM
                    || h > FAVICON_MAX_DIM
                {
                    return None;
                }
                let rect = Rect {
                    X: 0,
                    Y: 0,
                    Width: w as i32,
                    Height: h as i32,
                };
                let mut data = BitmapData::default();
                // PixelFormat32bppARGB GDI+ (BGRA di memori).
                const PIXEL_FORMAT_32BPP_ARGB: i32 = 2498570;
                if GdipBitmapLockBits(
                    bitmap,
                    &rect,
                    ImageLockModeRead as u32,
                    PIXEL_FORMAT_32BPP_ARGB,
                    &mut data,
                ) != Ok
                {
                    return None;
                }
                let stride = data.Stride;
                let span = (stride.unsigned_abs() as usize)
                    .checked_mul(h as usize - 1)?
                    .checked_add(w as usize * 4)?;
                let base = if stride < 0 {
                    (data.Scan0 as *const u8).add((h as usize - 1) * stride.unsigned_abs() as usize)
                } else {
                    data.Scan0 as *const u8
                };
                let src = std::slice::from_raw_parts(base, span);
                let pixels = downscale_bgra_to_16(src, w, h, stride);
                let _ = GdipBitmapUnlockBits(bitmap, &mut data);
                pixels.map(std::sync::Arc::new)
            })();
            let _ = GdipDisposeImage(bitmap as *mut GpImage);
            result
        }
    }

    /// Minta favicon halaman sekarang ke WebView2 (stream ikon
    /// yang sudah diambil mesin web; bukan unduhan sendiri).
    /// Format diminta PNG; validasi magic tetap menolak apa pun
    /// selain PNG/ICO. Hasil basi dibuang di penerima lewat
    /// token + origin.
    fn request_favicon(
        view: &WebView,
        id: u64,
        origin: String,
        proxy: EventLoopProxy<UserEvent>,
    ) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_15;
        use windows_core::Interface;
        if let Ok(wv15) = view.webview().cast::<ICoreWebView2_15>() {
            request_favicon_wv15(&wv15, id, origin, proxy);
        }
    }

    /// Daftarkan FaviconChanged satu webview. Origin diambil
    /// dari Source sender saat event, bukan dari URL tab yang
    /// bisa sudah bergeser.
    /// Ambil string PWSTR dari WebView2 lalu bebaskan
    /// alokasi CoTaskMem-nya. Semua string keluar COM
    /// WebView2 wajib lewat sini; tanpa bebas, tiap
    /// event membocorkan satu alokasi di proses shell.
    unsafe fn pwstr_take(value: windows_core::PWSTR) -> String {
        let out = value.to_string().unwrap_or_default();
        if !value.is_null() {
            windows_sys::Win32::System::Com::CoTaskMemFree(
                value.as_ptr() as *const core::ffi::c_void,
            );
        }
        out
    }

    fn install_favicon(view: &WebView, id: u64, proxy: EventLoopProxy<UserEvent>) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_15;
        use webview2_com::FaviconChangedEventHandler;
        use windows_core::{Interface, PWSTR};
        let Ok(wv15) = view.webview().cast::<ICoreWebView2_15>() else {
            return;
        };
        let handler = FaviconChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(sender) = sender else { return Ok(()) };
            let mut uri = PWSTR::null();
            let url = unsafe {
                if sender.Source(&mut uri).is_err() {
                    return Ok(());
                }
                pwstr_take(uri)
            };
            if let Some(origin) = site_origin(&url) {
                // Sender adalah webview tab ini; bungkus ulang
                // secukupnya buat request_favicon lewat cast.
                if let Ok(wv15) = sender.cast::<ICoreWebView2_15>() {
                    request_favicon_wv15(&wv15, id, origin, proxy.clone());
                }
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        unsafe {
            let _ = wv15.add_FaviconChanged(&handler, &mut token);
        }
    }

    /// Daftarkan SourceChanged + HistoryChanged satu
    /// webview. Situs SPA (YouTube/GitHub/Gmail) pindah
    /// rute pushState/hash tanpa navigasi dokumen baru,
    /// jadi handler navigasi wry tidak pernah terpanggil
    /// dan alamat tab basi. Source dibaca dari sender
    /// saat event; IsNewDocument membedakan dokumen baru
    /// dari rute sedokumen. HistoryChanged menutup rute
    /// yang hanya menggeser riwayat (back/forward
    /// sedokumen, hash) bila SourceChanged tidak datang.
    fn install_source_watch(view: &WebView, id: u64, proxy: EventLoopProxy<UserEvent>) {
        use webview2_com::{HistoryChangedEventHandler, SourceChangedEventHandler};
        use windows_core::PWSTR;
        let read_source = |sender: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2| {
            let mut uri = PWSTR::null();
            unsafe {
                if sender.Source(&mut uri).is_err() {
                    return None;
                }
                let url = pwstr_take(uri);
                if url.is_empty() { None } else { Some(url) }
            }
        };
        let proxy_src = proxy.clone();
        let handler = SourceChangedEventHandler::create(Box::new(move |sender, args| {
            let Some(sender) = sender else { return Ok(()) };
            let mut is_new = windows_core::BOOL(0);
            if let Some(args) = args {
                unsafe {
                    let _ = args.IsNewDocument(&mut is_new);
                }
            }
            if let Some(url) = read_source(&sender) {
                let _ = proxy_src.send_event(UserEvent::SourceChanged(
                    id,
                    url,
                    is_new.as_bool(),
                ));
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        unsafe {
            let _ = view.webview().add_SourceChanged(&handler, &mut token);
        }
        let handler = HistoryChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(sender) = sender else { return Ok(()) };
            if let Some(url) = read_source(&sender) {
                // Bukan dokumen baru menurut event ini:
                // SourceChanged yang menentukan busy reset
                // dan pencatatan riwayat dokumen baru.
                let _ = proxy.send_event(UserEvent::SourceChanged(id, url, false));
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        unsafe {
            let _ = view.webview().add_HistoryChanged(&handler, &mut token);
        }
    }

    fn request_favicon_wv15(
        wv15: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_15,
        id: u64,
        origin: String,
        proxy: EventLoopProxy<UserEvent>,
    ) {
        use webview2_com::GetFaviconCompletedHandler;
        use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG;
        let token = favicon_next_token();
        let handler = GetFaviconCompletedHandler::create(Box::new(move |code, stream| {
            let pixels = match (code, stream) {
                (Ok(()), Some(stream)) => {
                    read_favicon_stream(&stream).and_then(|b| decode_favicon(&b))
                }
                _ => None,
            };
            let _ = proxy.send_event(UserEvent::Favicon(id, token, origin.clone(), pixels));
            Ok(())
        }));
        unsafe {
            let _ = wv15.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &handler);
        }
    }

    /// Daftarkan pemantau error sertifikat satu webview:
    /// host (ICoreWebView2_14) melaporkan kategori error +
    /// URI permintaan; tindakan bawaan WebView2 tidak
    /// diubah (tidak ada bypass dari Hampa), panel info
    /// keamanan hanya melabeli host itu tidak valid.
    /// Memori saja, tidak pernah masuk log/disk.
    fn install_cert_watch(view: &WebView, id: u64, proxy: EventLoopProxy<UserEvent>) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_14;
        use webview2_com::ServerCertificateErrorDetectedEventHandler;
        use windows_core::{Interface, PWSTR};
        let Ok(wv14) = view.webview().cast::<ICoreWebView2_14>() else {
            return;
        };
        let handler =
            ServerCertificateErrorDetectedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                let mut status = webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_ERROR_STATUS(0);
                let mut uri = PWSTR::null();
                let (code, url) = unsafe {
                    if args.ErrorStatus(&mut status).is_err()
                        || args.RequestUri(&mut uri).is_err()
                    {
                        return Ok(());
                    }
                    (status.0, pwstr_take(uri))
                };
                if !url.is_empty() {
                    let _ = proxy.send_event(UserEvent::CertError(id, url, code));
                }
                Ok(())
            }));
        let mut token: i64 = 0;
        unsafe {
            let _ = wv14.add_ServerCertificateErrorDetected(&handler, &mut token);
        }
    }

    // Handler NewWindowRequested host sendiri:
    // handler wry hanya menolak jendela bawaan,
    // handler ini yang meneruskan permintaan ke
    // App lengkap dengan IsUserInitiated, jadi
    // popup otomatis tanpa gestur user bisa
    // diblokir dan popunder lintas situs tidak
    // mencuri fokus. Jenis anak jenis tertangkap
    // tab sumbernya (Eir), ditetapkan sebelum
    // navigasi apa pun dimulai.
    thread_local! {
        /// Deferral NewWindowRequested menunggu keputusan
        /// App: tab anak dibuat dulu (about:blank), lalu
        /// SetNewWindow memasangnya sebagai jendela anak
        /// host sehingga window.opener/postMessage/close
        /// OAuth tetap jalan. Tanpa ini popup kehilangan
        /// opener dan login SSO menggantung.
        static PENDING_OPENERS: std::cell::RefCell<Vec<(
            u64,
            webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2NewWindowRequestedEventArgs,
            webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Deferral,
        )>> = const { std::cell::RefCell::new(Vec::new()) };
        static NEXT_OPENER_SEQ: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    }

    fn complete_opener(seq: u64, view: Option<&WebView>) -> bool {
        if seq == 0 { return false; }
        let pending = PENDING_OPENERS.with(|cell| {
            let mut v = cell.borrow_mut();
            v.iter().position(|(s, _, _)| *s == seq).map(|i| v.remove(i))
        });
        let Some((_, args, deferral)) = pending else { return false };
        unsafe {
            let mut ok = false;
            if let Some(view) = view {
                ok = args.SetNewWindow(&view.webview()).is_ok();
            }
            let _ = args.SetHandled(true);
            let _ = deferral.Complete();
            ok
        }
    }

    fn install_new_window_watch(
        view: &WebView,
        id: u64,
        kind: Kind,
        proxy: EventLoopProxy<UserEvent>,
    ) {
        use webview2_com::NewWindowRequestedEventHandler;
        use windows_core::PWSTR;
        let handler =
            NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                let mut uri = PWSTR::null();
                let mut initiated = windows_core::BOOL(0);
                let (url, user_initiated) = unsafe {
                    if args.Uri(&mut uri).is_err() {
                        let _ = args.SetHandled(true);
                        return Ok(());
                    }
                    let _ = args.IsUserInitiated(&mut initiated);
                    (pwstr_take(uri), initiated.as_bool())
                };
                // Tahan keputusan host lewat deferral
                // sampai App memutuskan tab anak/blokir.
                let seq = match unsafe { args.GetDeferral() } {
                    Ok(deferral) => {
                        let seq = NEXT_OPENER_SEQ.with(|c| { let s = c.get(); c.set(s + 1); s });
                        PENDING_OPENERS.with(|cell| cell.borrow_mut().push((seq, args.clone(), deferral)));
                        seq
                    }
                    Err(_) => {
                        unsafe { let _ = args.SetHandled(true); }
                        0
                    }
                };
                if proxy.send_event(UserEvent::NewWindow(
                    url,
                    kind,
                    id,
                    user_initiated,
                    seq,
                )).is_err() {
                    complete_opener(seq, None);
                }
                Ok(())
            }));
        let mut token: i64 = 0;
        unsafe {
            let _ = view
                .webview()
                .add_NewWindowRequested(&handler, &mut token);
        }
    }

    /// Handler ProcessFailed host: tanpa ini proses
    /// browser/renderer yang mati meninggalkan tab
    /// hitam tanpa pesan dan refresh tidak
    /// memulihkan. Event diteruskan ke App yang
    /// memutuskan bangun ulang/muat ulang/beri tahu
    /// lewat process_failed_action. Exit code dibaca
    /// dari args2 bila runtime menyediakannya.
    fn install_process_failed(
        view: &WebView,
        id: u64,
        proxy: EventLoopProxy<UserEvent>,
    ) {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PROCESS_FAILED_KIND, ICoreWebView2ProcessFailedEventArgs2,
        };
        use webview2_com::ProcessFailedEventHandler;
        use windows_core::Interface;
        let handler =
            ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND(9);
                let mut exit_code: i32 = 0;
                unsafe {
                    let _ = args.ProcessFailedKind(&mut kind);
                    if let Ok(args2) =
                        args.cast::<ICoreWebView2ProcessFailedEventArgs2>()
                    {
                        let _ = args2.ExitCode(&mut exit_code);
                    }
                }
                let _ = proxy.send_event(UserEvent::ProcessFailed(
                    id,
                    kind.0,
                    exit_code,
                ));
                Ok(())
            }));
        let mut token: i64 = 0;
        unsafe {
            let _ = view.webview().add_ProcessFailed(&handler, &mut token);
        }
    }

    /// Zoom halaman (Ctrl+plus/minus/wheel bawaan
    /// WebView2) dilaporkan host supaya tab.zoom dan
    /// zoom per situs tidak basi lalu dipaksa balik
    /// saat navigasi berikutnya.
    fn install_zoom_watch(view: &WebView, id: u64, proxy: EventLoopProxy<UserEvent>) {
        use webview2_com::ZoomFactorChangedEventHandler;
        let handler = ZoomFactorChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(controller) = sender {
                let mut zoom = 0.0f64;
                if unsafe { controller.ZoomFactor(&mut zoom) }.is_ok() && zoom > 0.0 {
                    let _ = proxy.send_event(UserEvent::ZoomChanged(id, zoom));
                }
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        unsafe {
            let _ = view.controller().add_ZoomFactorChanged(&handler, &mut token);
        }
    }

    /// Daftarkan handler PermissionRequested satu
    /// webview. Origin peminta dibaca dari URI event
    /// host (frame peminta, iframe lintas origin kunci
    /// origin-nya sendiri dan tidak mewarisi izin
    /// situs utama). Gerbang logic menentukan: ditolak
    /// tanpa dialog (HTTP bukan loopback buat izin
    /// sensitif, origin buram, jenis tidak dikenal),
    /// bawaan host buat izin ringan, atau ditanyakan
    /// ke user lewat panel native dengan deferral.
    /// Keputusan tersimpan hanya dibaca tab normal;
    /// tab privat/Sekali Pakai selalu ditanya dan
    /// jawabannya tidak pernah disimpan. Nol renderer/
    /// proses baru: handler di webview yang sama.
    fn install_permission_handler(
        view: &WebView,
        id: u64,
        kind: Kind,
        shared: PermissionShared,
        proxy: EventLoopProxy<UserEvent>,
    ) {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
            COREWEBVIEW2_PERMISSION_STATE_DENY,
            ICoreWebView2PermissionRequestedEventArgs3,
        };
        use webview2_com::PermissionRequestedEventHandler;
        use windows_core::{Interface, PWSTR};
        let normal = kind == Kind::Normal;
        let handler =
            PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                // Keputusan tidak boleh disimpan host di
                // profil WebView2-nya sendiri (tab privat
                // bisa bocor ke profil bersama); kalau
                // runtime terlalu tua buat mematikan ini,
                // tolak saja daripada menyimpan diam-diam.
                let saves_off = args
                    .cast::<ICoreWebView2PermissionRequestedEventArgs3>()
                    .map(|a3| unsafe { a3.SetSavesInProfile(false).is_ok() })
                    .unwrap_or(false);
                let mut uri = PWSTR::null();
                let mut code = COREWEBVIEW2_PERMISSION_KIND(0);
                let (uri, code) = unsafe {
                    if args.Uri(&mut uri).is_err()
                        || args.PermissionKind(&mut code).is_err()
                    {
                        let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                        return Ok(());
                    }
                    (pwstr_take(uri), code.0)
                };
                if !saves_off {
                    unsafe {
                        let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                    }
                    return Ok(());
                }
                let perm_kind = SitePermissionKind::from_code(code);
                let set_state = |allow: bool| unsafe {
                    let _ = args.SetState(if allow {
                        COREWEBVIEW2_PERMISSION_STATE_ALLOW
                    } else {
                        COREWEBVIEW2_PERMISSION_STATE_DENY
                    });
                };
                match permission_gate(&uri, perm_kind) {
                    PermissionGate::Deny => set_state(false),
                    PermissionGate::HostDefault => {
                        // Izin ringan: keputusan tersimpan
                        // tab normal dihormati, selain itu
                        // keadaan bawaan host tidak diubah.
                        if normal {
                            if let Some(origin) = site_origin(&uri) {
                                let stored = shared.borrow().decisions.iter().find_map(
                                    |(o, k, allowed)| {
                                        (o == &origin && *k == perm_kind)
                                            .then_some(*allowed)
                                    },
                                );
                                if let Some(allowed) = stored {
                                    set_state(allowed);
                                }
                            }
                        }
                    }
                    PermissionGate::Ask(origin) => {
                        if normal {
                            let stored = shared.borrow().decisions.iter().find_map(
                                |(o, k, allowed)| {
                                    (o == &origin && *k == perm_kind).then_some(*allowed)
                                },
                            );
                            if let Some(allowed) = stored {
                                set_state(allowed);
                                return Ok(());
                            }
                        }
                        let deferral = unsafe { args.GetDeferral() };
                        let Ok(deferral) = deferral else {
                            set_state(false);
                            return Ok(());
                        };
                        let token = {
                            let mut inner = shared.borrow_mut();
                            if inner.pending.len() >= MAX_PENDING_PERMISSIONS {
                                None
                            } else {
                                inner.next_token += 1;
                                let token = inner.next_token;
                                inner.pending.push(PendingPermission {
                                    tab: id,
                                    origin,
                                    kind: perm_kind,
                                    normal,
                                    args: args.clone(),
                                    deferral: deferral.clone(),
                                });
                                Some(token)
                            }
                        };
                        match token {
                            Some(token) => {
                                let _ = proxy.send_event(UserEvent::PermissionAsk(token));
                            }
                            None => {
                                // Antrean penuh: tolak sekali
                                // tanpa dialog, deferral tetap
                                // diselesaikan jujur.
                                set_state(false);
                                unsafe {
                                    let _ = deferral.Complete();
                                }
                            }
                        }
                    }
                }
                Ok(())
            }));
        let mut token: i64 = 0;
        unsafe {
            let _ = view
                .webview()
                .add_PermissionRequested(&handler, &mut token);
        }
    }

    /// Ambil cookie situs aktif dari CookieManager host
    /// (ICoreWebView2_2) buat URI tab aktif. Nilai cookie
    /// tidak pernah dibaca: hanya nama/domain/path/
    /// kedaluwarsa/flag yang keluar dari handler, maks
    /// MAX_SITE_COOKIES_SHOWN baris tampil + total jumlah +
    /// kunci hapus (nama, domain, path) semua cookie.
    /// Gagal di titik mana pun mengirim None biar panel
    /// jujur tidak tersedia, bukan menggantung.
    fn request_site_cookies(
        view: &WebView,
        token: u64,
        id: u64,
        url: String,
        proxy: EventLoopProxy<UserEvent>,
    ) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
        use webview2_com::GetCookiesCompletedHandler;
        use windows_core::{HSTRING, Interface, PWSTR};
        let fail = |proxy: &EventLoopProxy<UserEvent>| {
            let _ = proxy.send_event(UserEvent::SiteCookies(token, id, url.clone(), None));
        };
        let Ok(manager) = view
            .webview()
            .cast::<ICoreWebView2_2>()
            .and_then(|wv2| unsafe { wv2.CookieManager() })
        else {
            fail(&proxy);
            return;
        };
        let proxy_handler = proxy.clone();
        let url_handler = url.clone();
        let handler = GetCookiesCompletedHandler::create(Box::new(move |code, list| {
            let result = match (code, list) {
                (Ok(()), Some(list)) => {
                    let mut count: u32 = 0;
                    let total = unsafe {
                        if list.Count(&mut count).is_ok() {
                            count as usize
                        } else {
                            0
                        }
                    };
                    let mut shown: Vec<CookieInfo> = Vec::new();
                    let mut keys: Vec<(String, String, String)> = Vec::new();
                    for i in 0..count {
                        let Ok(cookie) = (unsafe { list.GetValueAtIndex(i) }) else {
                            continue;
                        };
                        let read = |get: &dyn Fn(*mut PWSTR) -> windows_core::Result<()>| {
                            let mut value = PWSTR::null();
                            unsafe {
                                if get(&mut value).is_ok() {
                                    pwstr_take(value)
                                } else {
                                    String::new()
                                }
                            }
                        };
                        // Nilai cookie sengaja tidak pernah
                        // dibaca di sini.
                        let name = read(&|p| unsafe { cookie.Name(p) });
                        let domain = read(&|p| unsafe { cookie.Domain(p) });
                        let path = read(&|p| unsafe { cookie.Path(p) });
                        keys.push((name.clone(), domain.clone(), path.clone()));
                        if shown.len() < MAX_SITE_COOKIES_SHOWN {
                            let mut expires = 0f64;
                            let mut secure = windows_core::BOOL(0);
                            let mut http_only = windows_core::BOOL(0);
                            let mut session = windows_core::BOOL(0);
                            let mut same_site = webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_COOKIE_SAME_SITE_KIND(0);
                            unsafe {
                                let _ = cookie.Expires(&mut expires);
                                let _ = cookie.IsSecure(&mut secure);
                                let _ = cookie.IsHttpOnly(&mut http_only);
                                let _ = cookie.IsSession(&mut session);
                                let _ = cookie.SameSite(&mut same_site);
                            }
                            shown.push(CookieInfo {
                                name,
                                domain,
                                path,
                                expires_unix: if expires.is_finite() && expires > 0.0 {
                                    Some(expires as i64)
                                } else {
                                    None
                                },
                                secure: secure.as_bool(),
                                http_only: http_only.as_bool(),
                                same_site: Some(same_site.0),
                                session: session.as_bool(),
                            });
                        }
                    }
                    Some((total, shown, keys))
                }
                _ => None,
            };
            let _ = proxy_handler.send_event(UserEvent::SiteCookies(
                token,
                id,
                url_handler.clone(),
                result,
            ));
            Ok(())
        }));
        let uri = HSTRING::from(url.as_str());
        let started = unsafe { manager.GetCookies(&uri, &handler) }.is_ok();
        if !started {
            fail(&proxy);
        }
    }

    /// Hapus cookie situs ini lewat CookieManager host per
    /// kunci (nama, domain, path) hasil GetCookies tadi.
    /// Domain kosong diganti host tab aktif. Mengembalikan
    /// jumlah panggilan hapus yang diterima host.
    fn delete_site_cookies(
        view: &WebView,
        url: &str,
        keys: &[(String, String, String)],
    ) -> usize {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
        use windows_core::{HSTRING, Interface};
        let Ok(manager) = view
            .webview()
            .cast::<ICoreWebView2_2>()
            .and_then(|wv2| unsafe { wv2.CookieManager() })
        else {
            return 0;
        };
        let host = host_of(url).unwrap_or_default();
        let mut done = 0usize;
        for (name, domain, path) in keys {
            let domain = if domain.is_empty() { host.as_str() } else { domain.as_str() };
            let path = if path.is_empty() { "/" } else { path.as_str() };
            let ok = unsafe {
                manager.DeleteCookiesWithDomainAndPath(
                    &HSTRING::from(name.as_str()),
                    &HSTRING::from(domain),
                    &HSTRING::from(path),
                )
            }
            .is_ok();
            if ok {
                done += 1;
            }
        }
        done
    }

    /// Pasang ekstensi aktif ke profil WebView2 lewat API resmi
    /// AddBrowserExtension. Gagal per ekstensi dicatat, tidak
    /// menjatuhkan tab. Dipanggil sekali sebelum navigasi pertama
    /// supaya content script ikut jalan di halaman pertama.
    fn install_extensions(view: &WebView, dirs: &[PathBuf]) {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2Profile7, ICoreWebView2_13,
        };
        use webview2_com::ProfileAddBrowserExtensionCompletedHandler;
        use windows_core::{HSTRING, Interface};
        let wv = view.webview();
        unsafe {
            let profile = match wv
                .cast::<ICoreWebView2_13>()
                .and_then(|w| w.Profile())
                .and_then(|p| p.cast::<ICoreWebView2Profile7>())
            {
                Ok(p) => p,
                Err(e) => {
                    append_debug_log(&format!(
                        "profil ekstensi tidak tersedia: {e}"
                    ));
                    return;
                }
            };
            for dir in dirs {
                let nama = dir.display().to_string();
                let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
                    move |code, ext| {
                        let id = ext
                            .and_then(|e| {
                                let mut id = windows_core::PWSTR::null();
                                e.Id(&mut id).ok().map(|_| pwstr_take(id))
                            })
                            .unwrap_or_default();
                        append_debug_log(&format!(
                            "ekstensi {nama} selesai kode {code:?} id {id}"
                        ));
                        Ok(())
                    },
                ));
                if let Err(e) = profile.AddBrowserExtension(&HSTRING::from(dir.as_path()), &handler)
                {
                    append_debug_log(&format!(
                        "ekstensi {} gagal dipasang: {e}",
                        dir.display()
                    ));
                }
            }
        }
    }

    /// Adblock subresource: interceptor WebResourceRequested
    /// memblokir script/gambar/fetch/iframe dari domain iklan &
    /// tracker dengan respons 403 kosong, sebelum jaringan.
    /// Filter per domain terblokir saja, jadi permintaan situs
    /// biasa tidak pernah masuk handler (RAM/CPU tetap hemat).
    /// Pengecualian per situs diperiksa dari host halaman
    /// tab ini (TabAdblock, diperbarui handler navigasi)
    /// melawan cermin daftar profil aktif; pemanggil tab
    /// privat/Sekali Pakai memberi daftar kosong supaya
    /// pengecualian tersimpan tidak berlaku di sana.
    /// Penghitung tab naik hanya sesudah respons blokir
    /// benar-benar terpasang, bukan saat permintaan sekadar
    /// cocok daftar.
    fn install_adblock(
        view: &WebView,
        on: std::rc::Rc<std::cell::Cell<bool>>,
        exceptions: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        state: TabAdblock,
    ) -> bool {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_22, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        };
        use webview2_com::WebResourceRequestedEventHandler;
        use windows_core::{HSTRING, Interface, PWSTR};
        let wv = view.webview();
        let env = view.environment();
        // API lama AddWebResourceRequestedFilter hanya
        // menjangkau permintaan dokumen utama: iframe
        // lintas-origin dan worker lolos. ICoreWebView2_22
        // dengan sumber ALL menjangkau semuanya; runtime
        // lama tanpa antarmuka itu jatuh ke API lama
        // (cakupan lebih sempit, tetap memblokir dokumen
        // utama) daripada adblock mati total.
        let wv22 = wv.cast::<ICoreWebView2_22>().ok();
        let mut ok = true;
        unsafe {
            for f in adblock_filters() {
                let uri = HSTRING::from(f.as_str());
                let added = match &wv22 {
                    Some(wv22) => wv22
                        .AddWebResourceRequestedFilterWithRequestSourceKinds(
                            &uri,
                            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                        )
                        .is_ok(),
                    None => false,
                };
                if !added
                    && wv.AddWebResourceRequestedFilter(
                        &uri,
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    ).is_err() { ok = false; }
            }
            let mut token: i64 = 0;
            if wv.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                    let _ = args.ResourceContext(&mut ctx);
                    let req = args.Request()?;
                    let mut uri = PWSTR::null();
                    req.Uri(&mut uri)?;
                    let url = pwstr_take(uri);
                    // Dokumen tujuan yang diloloskan dari
                    // situs dikecualikan: izin satu kali
                    // dihabiskan di sini apa pun keadaan
                    // sakelar/pengecualian sekarang, supaya
                    // izin sisa tidak bisa dipakai dokumen
                    // lain sesudah pengecualian dicabut.
                    if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
                        let mut allow = state.allow_first_document.borrow_mut();
                        if allow.is_some()
                            && *allow == host_of(&url)
                        {
                            *allow = None;
                            return Ok(());
                        }
                    }
                    if !adblock_active_for_host(
                        on.get(),
                        &exceptions.borrow(),
                        &state.host.borrow(),
                    ) {
                        return Ok(());
                    }
                    if should_block_subresource(
                        &url,
                        ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
                    ) {
                        let resp = env.CreateWebResourceResponse(
                            None, 403, &HSTRING::from("Blocked"),
                            &HSTRING::from("Content-Type: text/plain"),
                        ).or_else(|_| env.CreateWebResourceResponse(
                            None, 204, &HSTRING::from("Blocked"),
                            &HSTRING::from("Content-Type: text/plain"),
                        ));
                        if let Ok(resp) = resp {
                            if args.SetResponse(&resp).is_ok() {
                                state
                                    .blocked
                                    .set(state.blocked.get().saturating_add(1));
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            ).is_err() { ok = false; }
        }
        ok
    }

    /// Commit keadaan adblock saat dokumen benar-benar
    /// tampil (ContentLoading), bukan saat navigasi
    /// mulai: host halaman, penghitung blokir, dan
    /// tanda mendarat berpindah di sini dari pending
    /// yang disiapkan handler navigasi. Penghitung
    /// dikurangi snapshot awal navigasi, bukan direset
    /// buta, supaya blokir dokumen baru yang terjadi
    /// sebelum commit tetap terhitung. NavigationCompleted membersihkan
    /// pending sisa (navigasi gagal/unduhan/204 tanpa
    /// ContentLoading) supaya tidak commit belakangan.
    fn install_adblock_commit_watch(view: &WebView, state: TabAdblock) {
        use webview2_com::{
            ContentLoadingEventHandler, NavigationCompletedEventHandler,
        };
        use windows_core::PWSTR;
        let st = state.clone();
        let handler =
            ContentLoadingEventHandler::create(Box::new(move |sender, _args| {
                let Some(sender) = sender else { return Ok(()) };
                if st.pending_host.borrow().is_none() {
                    return Ok(());
                }
                let mut uri = PWSTR::null();
                let host = unsafe {
                    if sender.Source(&mut uri).is_ok() {
                        host_of(&pwstr_take(uri)).unwrap_or_default()
                    } else {
                        String::new()
                    }
                };
                let (pending, blocked_at_start) =
                    st.pending_host.borrow_mut().take().unwrap_or_default();
                *st.host.borrow_mut() = if host.is_empty() {
                    pending
                } else {
                    host
                };
                st.blocked.set(
                    st.blocked.get().saturating_sub(blocked_at_start),
                );
                st.landed.set(true);
                Ok(())
            }));
        let mut token: i64 = 0;
        unsafe {
            let _ = view.webview().add_ContentLoading(&handler, &mut token);
        }
        let handler = NavigationCompletedEventHandler::create(Box::new(
            move |_sender, _args| {
                *state.pending_host.borrow_mut() = None;
                Ok(())
            },
        ));
        let mut token: i64 = 0;
        unsafe {
            let _ = view
                .webview()
                .add_NavigationCompleted(&handler, &mut token);
        }
    }

    /// Tangkap ICoreWebView2DownloadOperation lewat handler
    /// DownloadStarting kedua, dipasang sesudah build webview
    /// supaya handler wry (terdaftar saat build) jalan duluan
    /// menentukan ResultFilePath ke folder Downloads. Handler
    /// ini tidak mengubah path, tidak SetHandled/SetCancel:
    /// cuma menyimpan operation berkunci path hasil buat
    /// jeda/lanjutkan/batalkan dari panel. Maks
    /// MAX_DOWNLOAD_OPERATIONS, lebih dari itu yang tertua
    /// dilepas (unduhannya tetap jalan).
    fn install_download_capture(view: &WebView, ops: DownloadOps) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_4;
        use webview2_com::DownloadStartingEventHandler;
        use windows_core::{Interface, PWSTR};
        let Ok(wv4) = view.webview().cast::<ICoreWebView2_4>() else {
            return;
        };
        let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let Ok(op) = (unsafe { args.DownloadOperation() }) else {
                return Ok(());
            };
            let mut path = PWSTR::null();
            let key = unsafe {
                if args.ResultFilePath(&mut path).is_ok() {
                    pwstr_take(path)
                } else {
                    String::new()
                }
            };
            if key.is_empty() {
                return Ok(());
            }
            let mut map = ops.borrow_mut();
            map.retain(|(k, _)| k != &key);
            map.push((key, op));
            while map.len() > MAX_DOWNLOAD_OPERATIONS {
                map.remove(0);
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        unsafe {
            let _ = wv4.add_DownloadStarting(&handler, &mut token);
        }
    }

    /// Operation buat satu entri panel: kunci path hasil
    /// persis dulu; kalau tidak ada (path hasil beda bentuk
    /// dari path entri), operation tunggal yang nama
    /// berkasnya sama. Nama ganda tidak ditebak.
    fn download_op_lookup(
        ops: &[(
            String,
            webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation,
        )],
        path: &str,
        name: &str,
    ) -> Option<(
        String,
        webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation,
    )> {
        if let Some((k, op)) = ops.iter().find(|(k, _)| k == path) {
            return Some((k.clone(), op.clone()));
        }
        let mut cocok = ops.iter().filter(|(k, _)| {
            k.rsplit(['\\', '/']).next() == Some(name)
        });
        match (cocok.next(), cocok.next()) {
            (Some((k, op)), None) => Some((k.clone(), op.clone())),
            _ => None,
        }
    }

    /// Tahap editor bookmark di kolom alamat yang sama:
    /// judul dulu, lalu alamat. Enter tahap judul lanjut
    /// ke alamat, Enter tahap alamat Simpan, Esc Batal di
    /// tahap mana pun. Tidak ada yang disimpan sebelum
    /// Simpan, dan batal tidak mengubah apa pun.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum BookmarkEditStage {
        Title,
        Url,
    }

    struct BookmarkEditState {
        index: usize,
        stage: BookmarkEditStage,
        /// Judul bersih hasil tahap pertama, menunggu alamat.
        title: String,
    }

    struct App {
        /// Jam monoton buat sampel kecepatan unduhan.
        started_at: Instant,
        store: Store,
        tabs: Vec<Tab>,
        active: usize,
        next_id: u64,
        panel: Panel,
        confirm_clear_history: bool,
        /// Toast gagal simpan sesi sudah ditampilkan buat
        /// rentetan gagal yang sama; reset saat simpan lolos.
        save_fail_notified: bool,
        /// Sakelar adblock bersama semua webview: toggle
        /// pengaturan langsung berlaku ke tab hidup.
        adblock_on: std::rc::Rc<std::cell::Cell<bool>>,
        /// Cermin pengecualian adblock per situs profil
        /// aktif, dipegang bersama handler webview tab
        /// normal supaya interceptor/navigasi memeriksa
        /// pengecualian tanpa membaca store. Handler tab
        /// privat/Sekali Pakai tidak pernah menerimanya
        /// (daftar kosong), jadi pengecualian tersimpan
        /// tidak berlaku di sana. Diperbarui tiap toggle
        /// panel Info situs sesudah settings tersimpan.
        adblock_exceptions: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        /// Argumen browser + ekstensi dibekukan saat
        /// webview pertama: environment yang sama menolak
        /// argumen berbeda, jadi ganti DNS/ekstensi di
        /// tengah sesi berlaku sesudah dibuka ulang dan
        /// tidak mematahkan pembuatan tab baru.
        session_browser: Option<(String, bool)>,
        confirm_clear_site_data: bool,
        extensions_loaded: bool,
        ram: u64,
        downloads: Vec<Download>,
        download_ops: DownloadOps,
        /// Path hasil yang sudah dipesan unduhan yang baru
        /// mulai, dipegang bersama handler unduhan tiap
        /// tab: dua unduhan bersamaan tidak pernah memilih
        /// nama yang sama dan tidak menimpa berkas selesai
        /// atau parsial yang sudah ada. Dilepas saat
        /// unduhannya selesai/gagal/jeda (berkasnya di
        /// disk sesudah itu), dibatasi jumlahnya.
        download_reserved: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        closed: Vec<ClosedTab>,
        closed_groups: Vec<ClosedGroup>,
        /// Nama grup tab yang dilipat: anggota selain yang
        /// pertama tersembunyi dari tab bar, tetap hidup/tidur.
        collapsed_groups: Vec<String>,
        /// Anak jendela-baru terakhir: (id tab sumber,
        /// id tab anak). Bukaan berurutan dari sumber
        /// yang sama berjangkar ke anak terakhir supaya
        /// urutan kliknya terjaga (Khonsu). Memori saja.
        last_new_window_child: Option<(u64, u64)>,
        /// Saran alamat terakhir buat tab `suggestions_tab`,
        /// sekalian favicon snapshot cache profil aktif
        /// (None = penanda netral); kosong di tab privat/
        /// sekali pakai, sesudah navigasi, dan ganti tab.
        suggestions: Vec<SuggestionSnap>,
        suggestions_tab: Option<u64>,
        /// Kueri panel cari tab + peta baris tampil ke indeks
        /// tab asli (dan id-nya buat cek baris basi) dari
        /// render terakhir. Memori saja: tidak pernah masuk
        /// disk/log/riwayat/sesi, dibersihkan saat panel
        /// cari tab dibuka dan ditutup/diganti panel lain.
        tab_search_query: String,
        tab_search_indices: Vec<usize>,
        tab_search_ids: Vec<u64>,
        /// Id tab yang disorot panah atas/bawah panel cari
        /// tab (masukan Hathor/Khonsu): terikat TabId
        /// stabil, bukan nomor baris, jadi Enter membuka
        /// tab persis itu walau daftar berubah. None =
        /// hasil pertama. Memori saja seperti kuerinya.
        tab_search_highlight: Option<u64>,
        /// Mode baca: dokumen hasil ekstraksi tab
        /// `reader_tab` pada URL `reader_url`, memori saja
        /// dan dibersihkan saat panel ditutup/diganti, ganti
        /// tab, atau tab itu navigasi. Tidak pernah masuk
        /// riwayat/sesi/cache/log/disk, termasuk tab privat
        /// dan Sekali Pakai. `reader_pending` = (token, id
        /// tab, URL) permintaan yang sedang terbang;
        /// `reader_unavailable` label jujur tidak tersedia.
        reader_doc: Option<ReaderDoc>,
        reader_tab: Option<u64>,
        reader_url: String,
        reader_pending: Option<(u64, u64, String)>,
        reader_unavailable: bool,
        /// Alasan label tidak tersedia (isi utama tidak
        /// ketemu, halaman masuk, atau isi iframe).
        reader_reason: ReaderUnavailable,
        reader_seq: u64,
        /// Token IPC per tab hidup: (id tab, token acak
        /// webview-nya). Diganti tiap webview dibuat ulang
        /// (bangun dari tidur), jadi token lama mati.
        ipc_tokens: Vec<(u64, u64)>,
        /// Gestur terakhir halaman: (id tab, waktu,
        /// klik di tautan?). Buat membedakan klik
        /// tautan asli dari klik pemutar yang membuka
        /// popunder lintas situs. Memori saja.
        last_gesture: Option<(u64, Instant, bool)>,
        /// Simpan sesi+riwayat rute SPA yang menunggu
        /// debounce: (id tab, url rute terakhir, sejak).
        /// Rute baru tab yang sama mengganti entri lama,
        /// jadi hanya rute terakhir yang dicatat sekali.
        /// Memori saja.
        source_save_pending: Vec<(u64, String, Instant)>,
        /// Bukaan tab latar lintas situs per tab
        /// sumber (id, waktu) buat batas rantai
        /// popunder. Memori saja, dipangkas berkala.
        background_opens: Vec<(u64, Instant)>,
        /// Pemulihan crash otomatis per tab (id,
        /// waktu) buat batas lingkaran crash.
        crash_recoveries: Vec<(u64, Instant)>,
        /// Peta baris panel mode baca yang bisa diklik:
        /// (nomor baris lukisan, alamat tautan bersih),
        /// dibangun ulang tiap panel_rows dari dokumen
        /// memori yang sama dan dibersihkan bersamanya.
        reader_link_rows: Vec<(usize, String)>,
        /// Peta baris daftar isi mode baca: (nomor baris
        /// lukisan, baris heading tujuannya); None buat
        /// kepala daftar isi yang kliknya membuka/melipat.
        /// Dibangun ulang tiap panel_rows dari dokumen
        /// memori yang sama dan dibersihkan bersamanya,
        /// tidak pernah ke disk/sesi/riwayat/log (Eir).
        reader_toc_rows: Vec<(usize, Option<usize>)>,
        /// Lipatan daftar isi pilihan user di panel ini:
        /// None = bawaan jumlah entri (terbuka maks 10
        /// entri, di atas itu tertutup, Frigg). Memori
        /// saja, dibuang bersama dokumen mode baca.
        reader_toc_open: Option<bool>,
        /// Peta klik catatan kaki/endnote mode baca:
        /// (nomor baris lukisan, indeks blok tujuan,
        /// indeks blok penanda asal bila baris ini penanda).
        /// Baris penanda tujuannya blok isi catatan, baris
        /// isi catatan tujuannya penanda pertamanya.
        /// `reader_block_rows` memetakan indeks blok ke
        /// baris lukisannya sekarang (None buat penanda tak
        /// berpasangan yang tidak tampil), jadi lompatan
        /// tetap persis walau daftar isi dilipat/dibuka.
        /// `reader_note_return` = (blok isi catatan, blok
        /// penanda yang diklik) supaya klik isi catatan
        /// kembali ke posisi asal persis, bukan penanda
        /// pertama. Semua memori saja, dibersihkan bersama
        /// dokumen mode baca, tidak pernah ke disk/sesi/
        /// riwayat/log termasuk tab privat/Sekali Pakai.
        reader_note_rows: Vec<(usize, usize, Option<usize>)>,
        reader_block_rows: Vec<Option<usize>>,
        reader_note_return: Option<(usize, usize)>,
        /// Lipatan details/summary mode baca:
        /// `reader_fold_rows` memetakan baris judul
        /// lipatan ke id lipatannya, `reader_fold_overrides`
        /// pilihan buka/tutup user di panel ini menimpa
        /// keadaan awal atribut open halaman. Memori saja
        /// per dokumen, dibersihkan bersama dokumen mode
        /// baca (panel ditutup/diganti, ganti tab, tab
        /// navigasi), tidak pernah ke disk/sesi/riwayat/
        /// log termasuk tab privat/Sekali Pakai. Klik
        /// judul hanya membuka/menutup isi di panel yang
        /// sama; tautan di dalam summary baris tautan
        /// tersendiri sesudahnya dan kliknya mengikuti
        /// tautan, bukan membuka lipatan.
        reader_fold_rows: Vec<(usize, usize)>,
        reader_fold_overrides: Vec<(usize, bool)>,
        /// Picture-in-picture video: tab pemilik PiP menurut
        /// status terakhir dari halaman (`pip_tab`, token
        /// permintaan masuknya di `pip_token` buat mencocokkan
        /// laporan leavepictureinpicture), memori saja dan
        /// tidak pernah masuk disk/sesi/riwayat/log, termasuk
        /// tab privat dan Sekali Pakai. Tab pemilik tidak
        /// ditidurkan/di-suspend selama PiP aktif; tutup tab
        /// atau navigasinya membersihkan status ini.
        /// `pip_pending` = (token, id tab, URL) permintaan
        /// menu yang sedang terbang.
        pip_tab: Option<u64>,
        /// Keadaan layout terakhir per tab: (ptr webview,
        /// tampil, memori rendah, suspend, lebar, tinggi).
        /// Tick 1 detik tidak boleh memanggil set_visible/
        /// set_bounds/Resume/TrySuspend ulang tanpa perubahan:
        /// itu yang bikin kursor tangan di atas link berkedip
        /// tiap detik. Webview baru (crash recovery/bangun)
        /// ptr-nya beda, jadi selalu diterapkan sekali.
        layout_cache: std::collections::HashMap<u64, (usize, bool, bool, bool, u64, u64)>,
        pip_token: u64,
        /// URL tab pemilik PiP saat masuk; navigasi ke URL
        /// lain membersihkan status, navigasi sehalaman tidak.
        pip_url: String,
        pip_pending: Option<(u64, u64, String)>,
        pip_seq: u64,
        /// Info keamanan situs: tab/URL pemilik panel,
        /// permintaan cookie yang terbang (token, id, URL),
        /// baris cookie tampil (maks 50, tanpa nilai),
        /// total jumlah, kunci hapus (nama, domain, path),
        /// dan konfirmasi hapus dua klik. Memori saja,
        /// dibersihkan saat panel ditutup/diganti, tab
        /// navigasi, atau panel dibuka ulang; tidak pernah
        /// masuk riwayat/sesi/log/disk, termasuk tab
        /// privat dan Sekali Pakai.
        site_info_tab: Option<u64>,
        site_info_url: String,
        site_info_pending: Option<(u64, u64, String)>,
        site_info_state: SiteInfoState,
        site_info_cookies: Vec<CookieInfo>,
        site_info_total: usize,
        site_info_keys: Vec<(String, String, String)>,
        site_info_confirm_delete: bool,
        site_info_delete_row: Option<usize>,
        site_info_seq: u64,
        /// Jenis tab pemilik panel Info situs: tab
        /// privat/Sekali Pakai boleh melihat keamanan
        /// situsnya, tapi izin tersimpan profil normal
        /// tidak ditampilkan/diubah dari tab itu.
        /// Peta baris izin render terakhir ke jenisnya
        /// dan baris cabut semua, buat klik cabut
        /// langsung tanpa konfirmasi. Memori saja,
        /// dibersihkan bareng panelnya.
        site_info_kind: Kind,
        site_info_perm_rows: Vec<(usize, SitePermissionKind)>,
        site_info_revoke_all_row: Option<usize>,
        /// Baris "Salin host" render terakhir panel Info
        /// situs, hanya terisi bila halaman punya host;
        /// tanpa host barisnya tampil nonaktif dan tidak
        /// masuk peta klik ini.
        site_info_copy_host_row: Option<usize>,
        /// Baris "Salin origin" render terakhir panel
        /// Info situs, tepat sesudah baris "Salin host";
        /// hanya terisi bila halaman punya origin
        /// http/https sah, selain itu tampil nonaktif
        /// beralasan dan tidak masuk peta klik ini.
        site_info_copy_origin_row: Option<usize>,
        /// Baris "Salin alamat lengkap" render terakhir
        /// panel Info situs, tepat sesudah baris "Salin
        /// origin"; hanya terisi bila halaman punya
        /// alamat http/https sah, selain itu tampil
        /// nonaktif beralasan dan tidak masuk peta klik
        /// ini.
        site_info_copy_full_address_row: Option<usize>,
        /// Baris "Salin alamat bersih" render terakhir
        /// panel Info situs, tepat sesudah baris "Salin
        /// alamat lengkap"; hanya terisi bila halaman
        /// punya alamat http/https sah, selain itu tampil
        /// nonaktif beralasan dan tidak masuk peta klik
        /// ini.
        site_info_copy_clean_address_row: Option<usize>,
        /// Jenis izin yang baru dicabut dari panel Info
        /// situs ini: barisnya tetap tampil berlabel
        /// "Tanya dulu" di panel yang sama, urutan jenis
        /// tetap, tidak bisa diklik untuk memberi izin.
        /// Memori panel saja, tidak ditulis ke disk;
        /// dibersihkan saat panel tutup, ganti tab,
        /// navigasi, atau ganti profil.
        site_info_revoked: Vec<SitePermissionKind>,
        /// Baris adblock render terakhir panel Info
        /// situs (status per situs + jumlah diblokir di
        /// tab ini); hanya terisi buat tab normal yang
        /// host-nya bisa ditoggle pengecualiannya, tab
        /// privat/Sekali Pakai dan host bersama tampil
        /// berlabel tanpa masuk peta klik ini.
        site_info_adblock_row: Option<usize>,
        /// Panel QR alamat: tab pemilik, alamat bersih
        /// yang persis masuk QR, dan matriks modulnya.
        /// Memori saja selama panel terbuka, dibersihkan
        /// saat panel ditutup/diganti, ganti tab, tab
        /// pemilik navigasi ke alamat bersih lain, atau
        /// tab itu ditutup; tidak pernah masuk riwayat,
        /// sesi, log, atau disk, termasuk tab privat dan
        /// Sekali Pakai (hel).
        qr_tab: Option<u64>,
        qr_address: String,
        qr_code: Option<QrCode>,
        /// Error sertifikat terakhir per (id tab, host)
        /// dari host; dibuang saat tab navigasi ke host
        /// lain atau ditutup. Memori saja.
        cert_errors: Vec<(u64, String, i32)>,
        /// Izin situs bersama handler PermissionRequested:
        /// cermin keputusan tersimpan profil aktif +
        /// antrean pertanyaan menunggu user. Peta baris
        /// panel Izin situs ke (origin, jenis) render
        /// terakhir buat klik cabut; None = baris info.
        perm_shared: PermissionShared,
        perm_list_keys: Vec<Option<(String, SitePermissionKind)>>,
        /// Job simpan PDF yang sedang jalan (maks satu)
        /// dan urutan tokennya.
        pdf_job: Option<PdfJob>,
        pdf_seq: u64,
        /// Job tangkapan layar yang sedang jalan (maks
        /// satu) dan urutan tokennya.
        screenshot_job: Option<ScreenshotJob>,
        screenshot_seq: u64,
        /// Editor bookmark yang sedang jalan (panel Bookmark
        /// + kolom alamat), memori saja. Selama aktif klik
        /// baris panel diabaikan dan aksi lain membatalkannya
        /// dulu, jadi indeksnya tidak pernah basi diam-diam.
        bookmark_edit: Option<BookmarkEditState>,
        /// Saring bookmark panel Bookmark: kata kunci,
        /// apakah kolom alamat sedang jadi kolom cari,
        /// dan peta posisi hasil render terakhir ke
        /// indeks bookmark asli + pasangan judul/alamat
        /// yang terlihat buat cek baris basi. Memori
        /// saja: tidak pernah masuk disk/log/riwayat/
        /// sesi, dibersihkan saat panel ditutup/diganti
        /// dan saat profil diganti. Saringan tetap
        /// berlaku sesudah Enter dan selama edit hasil
        /// tersaring, lalu dinilai ulang sesudah edit.
        bookmark_search_query: String,
        bookmark_search_active: bool,
        bookmark_search_indices: Vec<usize>,
        bookmark_search_keys: Vec<(String, String)>,
        /// Saring riwayat panel Riwayat: kata kunci,
        /// apakah kolom alamat sedang jadi kolom cari,
        /// dan peta posisi hasil render terakhir ke
        /// indeks entri asli + tigaan judul/alamat/waktu
        /// yang terlihat buat cek baris basi. Memori
        /// saja: tidak pernah masuk disk/log/riwayat/
        /// sesi/saran alamat, dibersihkan saat panel
        /// ditutup/diganti dan saat profil diganti.
        /// Saringan tetap berlaku sesudah Enter.
        history_search_query: String,
        history_search_active: bool,
        history_search_indices: Vec<usize>,
        history_search_keys: Vec<(String, String, u64)>,
        /// Peta posisi bagian "Lanjut baca" panel
        /// Riwayat render terakhir ke indeks entri asli
        /// + tigaan judul/alamat/waktu yang terlihat,
        /// pola yang sama dengan hasil saringan. Isinya
        /// hanya dari riwayat profil aktif (privat dan
        /// sekali pakai tidak pernah masuk riwayat);
        /// memori saja, dibersihkan bareng saringan
        /// riwayat dan dihitung ulang tiap render panel.
        history_continue_indices: Vec<usize>,
        history_continue_keys: Vec<(String, String, u64)>,
        /// Saring daftar bacaan panel Daftar bacaan:
        /// kata kunci, pilihan status Semua/Belum
        /// dibaca/Sudah dibaca, apakah kolom alamat
        /// sedang jadi kolom cari, dan peta posisi hasil
        /// render terakhir ke indeks entri asli + empatan
        /// judul/alamat/waktu/status yang terlihat buat
        /// cek baris basi. Memori panel saja: tidak
        /// pernah masuk disk/log/sesi/saran alamat,
        /// dibersihkan saat panel ditutup/diganti, profil
        /// diganti, dan Esc keluar saringan (masukan
        /// Bragi). Saringan tetap berlaku sesudah Enter.
        reading_search_query: String,
        reading_search_active: bool,
        reading_status_filter: ReadingStatusFilter,
        reading_search_indices: Vec<usize>,
        reading_search_keys: Vec<(String, String, u64, bool)>,
        /// Konfirmasi hapus satu entri riwayat yang
        /// sedang dipersenjatai: (indeks asli, judul,
        /// alamat, waktu) entri yang terlihat. Klik
        /// kedua di baris hapus yang sama menghapus
        /// tepat entri itu; klik baris lain, ubah
        /// saringan, tutup/ganti panel, dan ganti profil
        /// membatalkannya. Memori saja.
        history_delete_confirm: Option<(usize, String, String, u64)>,
        /// Konfirmasi ekspor riwayat yang sedang
        /// dipersenjatai klik pertama tombol panel
        /// Riwayat: label tombol jadi peringatan berkas
        /// tidak terenkripsi berisi alamat lengkap
        /// profil aktif saja, klik kedua membuka dialog
        /// simpan. Klik baris lain, ubah saringan, Esc,
        /// tutup/ganti panel, dan ganti profil
        /// membatalkannya; dialog simpan dibatalkan
        /// tidak menulis apa pun. Memori saja.
        history_export_confirm: bool,
        /// Konfirmasi hapus satu bookmark yang sedang
        /// dipersenjatai: (indeks asli, judul, alamat,
        /// waktu klik pertama) bookmark yang terlihat.
        /// Klik kedua di baris hapus yang sama dalam
        /// beberapa detik menghapus tepat bookmark itu;
        /// klik baris lain, ubah saringan/urutan, Esc,
        /// tutup/ganti panel, ganti profil, aksi lain,
        /// dan lewat batas waktu membatalkannya. Memori
        /// saja.
        bookmark_delete_confirm: Option<(usize, String, String, Instant)>,
        /// Persetujuan klik pertama menambah bookmark dari
        /// tab privat/sekali pakai yang sedang menunggu
        /// klik kedua (Sif/Hermod): terikat tab, profil,
        /// jenis, dan alamat persis plus waktunya. Ganti
        /// tab, alamat berubah, tab ditutup, dan lewat 30
        /// detik membatalkannya. Memori saja, tidak pernah
        /// masuk disk/riwayat/sesi/log.
        private_bookmark_pending: Option<(PrivateBookmarkPending, Instant)>,
        /// Konfirmasi hapus satu entri daftar unduhan
        /// yang sedang dipersenjatai: (indeks asli,
        /// nama, path, state, url, waktu klik pertama)
        /// entri terminal yang terlihat. Klik kedua di
        /// baris hapus yang sama dalam beberapa detik
        /// menghapus tepat entri itu dari daftar saja,
        /// berkas di disk tetap ada; klik baris lain,
        /// Esc, tutup/ganti panel, ganti profil, dan
        /// lewat batas waktu membatalkannya. Memori saja.
        download_delete_confirm:
            Option<(usize, String, String, String, String, Instant)>,
        /// Konfirmasi batalkan satu unduhan aktif yang
        /// sedang dipersenjatai: (indeks asli, nama, path,
        /// state, url, waktu klik pertama) entri berjalan/
        /// jeda yang terlihat. Klik kedua di baris batalkan
        /// yang sama dalam beberapa detik memanggil Cancel()
        /// operation entri tepat itu; klik baris lain, Esc,
        /// tutup/ganti panel, ganti profil, dan lewat batas
        /// waktu membatalkannya. Memori saja.
        download_cancel_confirm:
            Option<(usize, String, String, String, String, Instant)>,
        /// Konfirmasi bersihkan semua catatan unduhan
        /// terminal yang sedang dipersenjatai: snapshot
        /// kunci persis (nama, path, state, url) entri
        /// selesai/gagal/dibatalkan saat klik pertama +
        /// waktunya. Klik kedua baris bersihkan dalam
        /// beberapa detik menghapus tepat entri snapshot
        /// itu dari daftar saja; entri yang baru terminal
        /// sesudahnya tetap tampil, berjalan/jeda tidak
        /// disentuh, berkas di disk tetap ada. Klik baris
        /// lain, Esc, tutup/ganti panel, ganti profil,
        /// dan lewat batas waktu membatalkannya. Memori
        /// saja, tidak ditulis ke disk/riwayat/sesi.
        download_clear_confirm:
            Option<(Vec<(String, String, String, String)>, Instant)>,
        /// Konfirmasi buka berkas berisiko (program, skrip,
        /// makro, penginstal) yang sedang dipersenjatai:
        /// (indeks asli, nama, path, state, url, waktu klik
        /// pertama) entri selesai yang terlihat. Klik kedua
        /// di baris "Buka berkas…" yang sama dalam beberapa
        /// detik membuka berkasnya lewat aplikasi bawaan
        /// sistem; klik baris lain, Esc, tutup/ganti panel,
        /// ganti profil, dan lewat batas waktu
        /// membatalkannya. Memori saja.
        download_open_confirm:
            Option<(usize, String, String, String, String, Instant)>,
        /// Kunci anti klik dobel buka berkas/folder:
        /// (nama, path, buka folder?, waktu klik terakhir
        /// yang benar-benar membuka). Klik beruntun entri
        /// dan aksi yang sama dalam jendela kunci diabaikan
        /// supaya berkas/folder tidak terbuka dua kali.
        /// Memori saja.
        download_open_lock: Option<(String, String, bool, Instant)>,
        /// Pilihan urutan panel Bookmark sedang dibuka.
        /// Memori saja; pilihan urutannya sendiri
        /// tersimpan per profil di settings profil aktif
        /// (Settings::bookmark_sort), bukan di sini.
        bookmark_sort_open: bool,
        /// Cache favicon memori profil aktif, tab normal saja.
        favicon_cache: FaviconCache,
        profile: String,
        /// Selama tab sesi dipulihkan di awal, simpan sesi
        /// ditahan: crash di tengah restore tidak menimpa
        /// session.json utuh dengan isi parsial.
        restoring: bool,
        proxy: EventLoopProxy<UserEvent>,
        shared_ctx: Option<WebContext>,
        /// Environment privat terpisah: ekstensi yang
        /// terpasang di profil normal tidak pernah
        /// ikut jalan di tab privat.
        private_ctx: Option<WebContext>,
        hwnd: isize,
        scale: f64,
    }

    impl App {
        fn content_rect(&self, w: f64, h: f64) -> Rect {
            Rect {
                position: LogicalPosition::new(0.0, CHROME_H as f64).into(),
                size: LogicalSize::new(w, (h - CHROME_H as f64).max(50.0)).into(),
            }
        }

        /// Lisensi dokumen pertama buat tab yang user
        /// buka eksplisit dari halaman yang sudah ada
        /// (bangun tab tidur, duplikat, pulihkan tab
        /// tertutup, buka di privat/Sekali Pakai): tanpa
        /// ini tab domain terblokir yang dulu mendarat
        /// lewat pengecualian bangun jadi kosong karena
        /// tanda mendarat tidak menyeberang tidur.
        /// Navigasi baru ke domain terblokir (alamat,
        /// popup otomatis) tidak lewat sini dan tetap
        /// diblokir; subresource sesudah dokumen pertama
        /// tetap dinilai adblock biasa.
        fn license_explicit_open(&self, url: &str, adblock: &TabAdblock) {
            if self.adblock_on.get() && is_blocked_url(url) {
                *adblock.allow_first_document.borrow_mut() = host_of(url);
            }
        }

        fn make_view(
            &mut self,
            window: &tao::window::Window,
            id: u64,
            kind: Kind,
            url: &str,
            w: f64,
            h: f64,
            reuse_dir: Option<PathBuf>,
            adblock_state: TabAdblock,
        ) -> (Option<WebView>, Option<WebContext>, Option<PathBuf>) {
            // Dokumen yang akan dimuat webview ini mulai
            // dari nol: host halaman buat pengecualian per
            // situs dan penghitung blokir dokumen ini.
            // Handler navigasi memperbaruinya lagi tiap
            // navigasi dokumen berikutnya di webview sama.
            *adblock_state.host.borrow_mut() =
                host_of(url).unwrap_or_default();
            adblock_state.blocked.set(0);
            adblock_state.landed.set(false);
            *adblock_state.pending_host.borrow_mut() = None;
            // Beranda native: tidak pernah membuat WebView2.
            if url == HOME_URL {
                return (None, None, None);
            }
            let ipc_token = ipc_random_token(id);
            self.ipc_tokens.retain(|(tid, _)| *tid != id);
            self.ipc_tokens.push((id, ipc_token));
            let proxy = self.proxy.clone();
            let proxy2 = self.proxy.clone();
            let proxy3 = self.proxy.clone();
            let proxy4 = self.proxy.clone();
            let proxy6 = self.proxy.clone();
            let adblock = self.adblock_on.clone();
            // Pengecualian per situs hanya tab normal:
            // handler privat/Sekali Pakai menerima daftar
            // kosong yang tidak pernah diperbarui, jadi
            // pengecualian tersimpan profil normal tidak
            // berlaku dan tidak terbaca dari sesi privat.
            let adblock_exceptions = if kind == Kind::Normal {
                self.adblock_exceptions.clone()
            } else {
                std::rc::Rc::new(std::cell::RefCell::new(Vec::new()))
            };
            let nav_adblock_exceptions = adblock_exceptions.clone();
            let nav_adblock_state = adblock_state.clone();
            let (args, extensions_on) = self
                .session_browser
                .get_or_insert_with(|| {
                    (
                        self.store.settings.browser_args(),
                        self.store.settings.extensions,
                    )
                })
                .clone();
            // Ekstensi hanya tab normal: privat dan Sekali Pakai
            // tidak menjalankan ekstensi apa pun.
            let ext_dirs: Vec<PathBuf> = if self.store.settings.extensions
                && kind == Kind::Normal
                && !self.extensions_loaded
            {
                let ext_root = app_dir().join("extensions");
                scan_extensions()
                    .iter()
                    .filter(|info| {
                        extension_enabled(info, &self.store.settings.disabled_extensions)
                    })
                    .map(|info| ext_root.join(&info.folder))
                    .collect()
            } else {
                Vec::new()
            };
            let dl_dir = downloads_dir();
            let reserved_dl = self.download_reserved.clone();

            let (mut ctx_owned, data_dir) = match kind {
                Kind::Normal | Kind::Private => (None, None),
                Kind::SekaliPakai => {
                    // Folder sendiri berpenanda kepemilikan
                    // instans ini; folder instans lain tidak
                    // pernah dipakai bersama (lihat
                    // claim_disposable_folder).
                    let dir = claim_disposable_folder(id, reuse_dir);
                    (Some(WebContext::new(Some(dir.clone()))), Some(dir))
                }
            };
            // Environment normal dan privat terpisah,
            // dibuat malas saat situs pertama dibuka.
            // Privat tidak berbagi profil dengan normal,
            // jadi ekstensi terpasang tidak ikut jalan
            // di tab privat.
            if self.shared_ctx.is_none() && kind == Kind::Normal {
                let dir = profile_local_dir().join("WebView2");
                let _ = std::fs::create_dir_all(&dir);
                self.shared_ctx = Some(WebContext::new(Some(dir)));
            }
            if self.private_ctx.is_none() && kind == Kind::Private {
                let dir = profile_local_dir().join("WebView2Private");
                let _ = std::fs::create_dir_all(&dir);
                self.private_ctx = Some(WebContext::new(Some(dir)));
            }
            let rect = self.content_rect(w, h);
            let ctx_ref: &mut WebContext = match kind {
                Kind::Normal => self.shared_ctx.as_mut().expect("ctx"),
                Kind::Private => self.private_ctx.as_mut().expect("ctx"),
                Kind::SekaliPakai => ctx_owned.as_mut().expect("ctx"),
            };

            let mut builder = WebViewBuilder::new_with_web_context(ctx_ref)
                .with_bounds(rect)
                .with_visible(true)
                .with_clipboard(true)
                .with_hotkeys_zoom(true)
                .with_incognito(kind == Kind::Private)
                .with_initialization_script(shortcut_script(id, ipc_token))
                .with_ipc_handler(move |req| {
                    let _ = proxy
                        .send_event(UserEvent::Ipc(id, req.body().clone()));
                })
                .with_navigation_handler(move |url| {
                    // Putuskan dulu: navigasi ditolak tidak
                    // pernah mengubah alamat tab, jadi bilah
                    // alamat selalu menunjuk halaman yang
                    // benar-benar tampil. Penolakan tetap
                    // dikabarkan buat toast, tanpa URL.
                    if !nav_allowed(&url) {
                        let _ = proxy2.send_event(UserEvent::NavBlocked(id, false));
                        return false;
                    }
                    // Keputusan adblock navigasi ini dari
                    // logic::adblock_nav_decision:
                    // pengecualian situs sumber atau host
                    // tujuan, izin satu kali popup, dan
                    // reload sesitus sesudah mendarat
                    // meloloskan tujuan terblokir;
                    // about:blank awal tab popup opener
                    // tidak menyentuh keadaan adblock sama
                    // sekali supaya izin satu kalinya
                    // tidak terhapus sebelum navigasi
                    // tujuannya. Di sini hanya izin satu
                    // kali yang diubah (interceptor dokumen
                    // tujuan membacanya sebelum dokumen
                    // commit, jadi tidak bisa menunggu) dan
                    // host tujuan dicatat sebagai pending:
                    // host halaman tampil, penghitung, dan
                    // tanda mendarat baru berpindah saat
                    // ContentLoading (install_adblock_
                    // commit_watch), supaya navigasi yang
                    // gagal/dibatalkan tidak mengubah
                    // keadaan halaman yang masih tampil.
                    // Rute SPA sedokumen tidak lewat sini.
                    let decision = adblock_nav_decision(
                        adblock.get(),
                        &nav_adblock_exceptions.borrow(),
                        &nav_adblock_state.host.borrow(),
                        nav_adblock_state.landed.get(),
                        &url,
                        nav_adblock_state
                            .allow_first_document
                            .borrow()
                            .as_deref(),
                    );
                    match decision {
                        AdblockNavDecision::Block => {
                            let _ = proxy2
                                .send_event(UserEvent::NavBlocked(id, true));
                            return false;
                        }
                        AdblockNavDecision::LeaveUntouched => {}
                        AdblockNavDecision::Allow => {
                            *nav_adblock_state
                                .allow_first_document
                                .borrow_mut() = None;
                            *nav_adblock_state.pending_host.borrow_mut() =
                                Some((
                                    host_of(&url).unwrap_or_default(),
                                    nav_adblock_state.blocked.get(),
                                ));
                        }
                        AdblockNavDecision::AllowKeepAllowance => {
                            *nav_adblock_state.pending_host.borrow_mut() =
                                Some((
                                    host_of(&url).unwrap_or_default(),
                                    nav_adblock_state.blocked.get(),
                                ));
                        }
                        AdblockNavDecision::AllowLicenseDocument => {
                            *nav_adblock_state
                                .allow_first_document
                                .borrow_mut() = host_of(&url);
                            *nav_adblock_state.pending_host.borrow_mut() =
                                Some((
                                    host_of(&url).unwrap_or_default(),
                                    nav_adblock_state.blocked.get(),
                                ));
                        }
                    }
                    let _ = proxy2.send_event(UserEvent::Nav(id, url.clone(), true));
                    true
                })
                .with_document_title_changed_handler(move |title| {
                    let _ = proxy3.send_event(UserEvent::Title(id, title));
                })
                .with_on_page_load_handler(move |event, url| {
                    if matches!(event, PageLoadEvent::Finished) {
                        let _ = proxy4.send_event(UserEvent::Loaded(id, url));
                    }
                })
                .with_new_window_req_handler(move |_url, _features| {
                    // Jendela bawaan host selalu ditolak;
                    // keputusan tab dibuat handler COM
                    // sendiri (install_new_window_watch)
                    // yang juga membaca IsUserInitiated
                    // buat melawan popup otomatis/popunder.
                    wry::NewWindowResponse::Deny
                })
                .with_download_started_handler(move |url, path| {
                    // Nama dasar dari nama usulan respons
                    // (path hasil bawaan host) bila ada,
                    // kalau tidak dari segmen terakhir URL.
                    // Nama akhir tidak pernah menimpa berkas
                    // selesai, parsial lama, atau unduhan
                    // aktif lain: yang sudah dipakai di disk
                    // atau dipesan unduhan yang baru mulai
                    // diberi akhiran (1), (2), dan seterusnya.
                    let suggested = path
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty());
                    let base = suggested.unwrap_or_else(|| {
                        url.rsplit('/')
                            .next()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("unduhan")
                            .split(['?', '#'])
                            .next()
                            .unwrap_or("unduhan")
                            .to_string()
                    });
                    let name = {
                        let reserved = reserved_dl.borrow();
                        download_unique_name(&base, |candidate| {
                            let dest = dl_dir.join(candidate);
                            dest.exists()
                                || reserved.iter().any(|p| {
                                    p.eq_ignore_ascii_case(
                                        &dest.to_string_lossy(),
                                    )
                                })
                        })
                    };
                    let dest = dl_dir.join(&name);
                    {
                        let mut reserved = reserved_dl.borrow_mut();
                        reserved.push(dest.to_string_lossy().into_owned());
                        while reserved.len() > 64 {
                            reserved.remove(0);
                        }
                    }
                    *path = dest.clone();
                    let _ = proxy6.send_event(UserEvent::DownloadStarted(
                        name,
                        dest.to_string_lossy().into_owned(),
                        url,
                        kind,
                        id,
                    ));
                    true
                });
            let proxy7 = self.proxy.clone();
            builder = builder.with_download_completed_handler(move |url, path, ok| {
                let _ = proxy7.send_event(UserEvent::DownloadDone(
                    url,
                    path.map(|p| p.to_string_lossy().into_owned()),
                    ok,
                    kind,
                ));
            });
            let hapus_dulu = kind != Kind::SekaliPakai
                && self.store.clear_site_data_pending();
            builder = builder
                .with_additional_browser_args(args)
                .with_browser_extensions_enabled(
                    extensions_on && kind == Kind::Normal,
                );
            // URL selalu ditunda sampai sesudah build, seperti
            // jalur ekstensi/hapus data: sakelar kata sandi dan
            // autofill diterapkan dulu sebelum navigasi pertama
            // dimulai, supaya sakelar mati (atau tab privat/
            // Sekali Pakai yang selalu mati) tidak telanjur
            // mengisi otomatis di muatan pertama. Tab tidur yang
            // bangun lewat sini ikut nilai sakelar terbaru.
            let autofill = password_autofill_enabled(
                self.store.settings.password_autofill,
                kind.as_str(),
            );
            match builder.build_as_child(window) {
                Ok(view) => {
                    if hapus_dulu {
                        // Hapus dimulai sebelum navigasi pertama
                        // dimulai, supaya situs tidak sempat tampil
                        // dalam keadaan login lama.
                        let _ = view.clear_all_browsing_data();
                        let _ = self.store.take_clear_site_data_pending();
                    }
                    if !ext_dirs.is_empty() {
                        install_extensions(&view, &ext_dirs);
                        self.extensions_loaded = true;
                    }
                    apply_password_autofill(&view, autofill);
                    // Sesudah build, sebelum navigasi pertama:
                    // handler wry sudah terdaftar duluan, jadi
                    // handler kedua ini membaca path hasil yang
                    // sudah ditentukan wry.
                    install_download_capture(&view, self.download_ops.clone());
                    // Handler izin sebelum navigasi pertama
                    // dimulai, supaya permintaan izin muatan
                    // awal tidak lolos ke perilaku bawaan host.
                    install_permission_handler(
                        &view,
                        id,
                        kind,
                        self.perm_shared.clone(),
                        self.proxy.clone(),
                    );
                    // Adblock, favicon, dan pemantau
                    // sertifikat dipasang sebelum navigasi
                    // pertama dimulai, supaya request awal
                    // tidak lolos. Handler adblock selalu
                    // terpasang dan membaca sakelar bersama,
                    // jadi toggle berlaku ke tab hidup.
                    if !install_adblock(
                        &view,
                        self.adblock_on.clone(),
                        adblock_exceptions,
                        adblock_state.clone(),
                    ) {
                        append_debug_log("adblock gagal dipasang di satu webview");
                        native::show_toast(self.hwnd, if self.store.settings.lang == "en" { "Adblock failed to install on this tab" } else { "Adblock gagal dipasang di tab ini" });
                    }
                    install_adblock_commit_watch(
                        &view,
                        adblock_state.clone(),
                    );
                    install_favicon(&view, id, self.proxy.clone());
                    install_source_watch(&view, id, self.proxy.clone());
                    install_cert_watch(&view, id, self.proxy.clone());
                    install_new_window_watch(&view, id, kind, self.proxy.clone());
                    install_process_failed(&view, id, self.proxy.clone());
                    install_zoom_watch(&view, id, self.proxy.clone());
                    let _ = view.load_url(url);
                    (Some(view), ctx_owned, data_dir)
                }
                Err(e) => {
                    // Hanya skema+host: path/query/token
                    // alamat tab privat tidak masuk log.
                    append_debug_log(&format!(
                        "gagal buat webview tab {id} url {}: {e}",
                        log_safe_url(url)
                    ));
                    (None, ctx_owned, data_dir)
                }
            }
        }

        fn new_tab(
            &mut self,
            window: &tao::window::Window,
            kind: Kind,
            url: &str,
            w: f64,
            h: f64,
            activate: bool,
        ) {
            self.clear_suggestions();
            let id = self.next_id;
            self.next_id += 1;
            let adblock = TabAdblock::new(url);
            let (mut view, mut ctx, mut data_dir) = if activate {
                self.make_view(window, id, kind, url, w, h, None, adblock.clone())
            } else {
                (None, None, None)
            };
            // WebView pertama sesudah aplikasi dibuka kadang gagal
            // state 0x8007139F saat environment baru dibuat; coba
            // sekali lagi supaya tab aktif tidak kosong.
            if view.is_none() && url != HOME_URL && activate {
                let retry =
                    self.make_view(window, id, kind, url, w, h, None, adblock.clone());
                view = retry.0;
                ctx = retry.1;
                data_dir = retry.2;
            }
            // Tab normal langsung memakai zoom tersimpan
            // origin-nya; tab restore yang belum dibuka cukup
            // peek, bangunnya nanti membaca yang terbaru lagi.
            let zoom = self.zoom_for_tab(kind, url, 1.0, activate);
            if let Some(view) = &view {
                let _ = view.zoom(zoom);
            }
            let title = if url == HOME_URL {
                "Tab baru".to_string()
            } else {
                host_of(url).unwrap_or_else(|| url.to_string())
            };
            self.tabs.push(Tab {
                id,
                kind,
                title,
                url: url.to_string(),
                view,
                ctx,
                data_dir,
                created: now_unix(),
                sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                last_active: Instant::now(),
                zoom,
                skip_history_once: false,
                pinned: false,
                group: None,
                muted: false,
                busy: false,
                loading: false,
                crashed: false,
                scroll_y: 0.0,
                restore_scroll: false,
                favicon: None,
                favicon_origin: None,
                favicon_watermark: 0,
                adblock,
            });
            if activate || self.tabs.len() == 1 {
                self.active = self.tabs.len() - 1;
                self.close_panel();
                self.layout(w, h);
                if url == HOME_URL {
                    native::focus_addr(false);
                }
            }
            self.save_session();
        }

        /// Tab baru Ctrl+T/tombol +: mewarisi jenis tab
        /// aktif (privat tetap privat, sekali pakai tetap
        /// sekali pakai), bukan selalu Normal.
        fn new_tab_inherited(
            &mut self,
            window: &tao::window::Window,
            w: f64,
            h: f64,
        ) {
            let kind = self
                .tabs
                .get(self.active)
                .map(|t| Kind::from_str(inherited_tab_kind(t.kind.as_str())))
                .unwrap_or(Kind::Normal);
            self.new_tab(window, kind, HOME_URL, w, h, true);
        }

        /// Duplikat tab aktif tepat di kanannya: jenis, URL, judul,
        /// dan zoom sama. Tab privat tetap privat, sekali pakai
        /// dapat folder barunya sendiri lewat make_view. Muat
        /// halaman duplikat tidak dicatat sebagai kunjungan baru.
        /// Duplikat tab ter-pin tidak ikut ter-pin dan mendarat
        /// tepat sesudah grup pin di kiri.
        fn duplicate_tab(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let Some(src) = self.tabs.get(self.active) else { return };
            let (kind, url, title, zoom, muted, group) = (
                src.kind,
                src.url.clone(),
                src.title.clone(),
                src.zoom,
                src.muted,
                // Duplikat tab grup masuk grup sama di kanan
                // asalnya (Athena/Hoenir); duplikat tab tersemat
                // tidak bergrup karena tab tersemat tidak bergrup.
                src.group.clone(),
            );
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let at = duplicate_insert_index(self.active, self.tabs.len(), &pinned);
            // Duplikat normal mengikuti zoom origin-nya yang
            // tersimpan; privat/sekali pakai mewarisi zoom tab
            // sumbernya tanpa membaca entri profil.
            let zoom = self.zoom_for_tab(kind, &url, zoom, true);
            let id = self.next_id;
            self.next_id += 1;
            let adblock = TabAdblock::new(&url);
            self.license_explicit_open(&url, &adblock);
            let (view, ctx, data_dir) =
                self.make_view(window, id, kind, &url, w, h, None, adblock.clone());
            if let Some(view) = &view {
                let _ = view.zoom(zoom);
                apply_mute(view, muted);
            }
            self.tabs.insert(at, Tab {
                id,
                kind,
                title,
                url,
                view,
                ctx,
                data_dir,
                created: now_unix(),
                sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                last_active: Instant::now(),
                zoom,
                skip_history_once: true,
                pinned: false,
                group,
                muted,
                busy: false,
                loading: false,
                crashed: false,
                scroll_y: 0.0,
                restore_scroll: false,
                favicon: None,
                favicon_origin: None,
                favicon_watermark: 0,
                adblock,
            });
            self.active = at;
            // Duplikat masuk grup terlipat membuka lipatannya,
            // hasil duplikat selalu terlihat (Athena).
            if let Some(g) = self.tabs[at].group.clone() {
                self.collapsed_groups.retain(|c| c != &g);
            }
            self.close_panel();
            self.layout(w, h);
            if self.tabs[at].url == HOME_URL {
                native::focus_addr(false);
            }
            self.save_session();
        }

        /// Tab hasil target=_blank/window.open: sejenis
        /// jenis tertangkap tab sumbernya (privat tetap
        /// privat incognito, sekali pakai dapat folder
        /// barunya sendiri lewat make_view, normal tetap
        /// normal), tepat sesudah tab sumber atau anak
        /// terakhir dari sumber yang sama, langsung aktif
        /// (Baldur/Khonsu). Grup hanya diteruskan ke anak
        /// normal dari sumber bergrup dan lipatannya
        /// dibuka supaya anak terlihat; pin tidak
        /// diwarisi. Tab sumber sudah ditutup: anak tetap
        /// sejenis dan mendarat di ujung strip (Freya).
        /// Riwayat/sesi mengikuti jenis anak lewat jalur
        /// Loaded/save_session yang memang hanya mencatat
        /// tab normal, jadi anak privat/sekali pakai
        /// tidak masuk riwayat, sesi pulihan, atau tab
        /// tertutup terakhir (Eir). Satu-satunya proses
        /// baru tab yang memang dibuka halaman atas klik
        /// user; tanpa shortcut baru.
        fn open_new_window_tab(
            &mut self,
            window: &tao::window::Window,
            kind: Kind,
            source_id: u64,
            url: &str,
            w: f64,
            h: f64,
            activate: bool,
            opener_seq: u64,
            adblock_allow_host: Option<String>,
        ) {
            if activate {
                self.clear_suggestions();
            }
            // Jangkar: anak terakhir dari sumber yang sama
            // bila masih hidup, kalau tidak tab sumbernya
            // sendiri; keduanya hilang berarti ujung strip.
            let anchor = self
                .last_new_window_child
                .filter(|(src, _)| *src == source_id)
                .and_then(|(_, child)| self.tabs.iter().position(|t| t.id == child))
                .or_else(|| self.tabs.iter().position(|t| t.id == source_id));
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let (at, group) = new_window_insert(anchor, kind.as_str(), url, &pinned, &groups);
            let zoom = self.zoom_for_tab(kind, url, 1.0, true);
            let id = self.next_id;
            self.next_id += 1;
            let initial = if opener_seq != 0 { "about:blank" } else { url };
            let adblock = TabAdblock::new(url);
            *adblock.allow_first_document.borrow_mut() = adblock_allow_host;
            let (view, ctx, data_dir) =
                self.make_view(window, id, kind, initial, w, h, None, adblock.clone());
            if let Some(view) = &view {
                let _ = view.zoom(zoom);
            }
            let title = host_of(url).unwrap_or_else(|| url.to_string());
            self.tabs.insert(
                at,
                Tab {
                    id,
                    kind,
                    title,
                    url: url.to_string(),
                    view,
                    ctx,
                    data_dir,
                    created: now_unix(),
                    sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                    last_active: Instant::now(),
                    zoom,
                    skip_history_once: false,
                    pinned: false,
                    group,
                    muted: false,
                    busy: false,
                loading: false,
                crashed: false,
                    scroll_y: 0.0,
                    restore_scroll: false,
                    favicon: None,
                    favicon_origin: None,
                    favicon_watermark: 0,
                    adblock,
                },
            );
            if opener_seq != 0 {
                let linked = complete_opener(opener_seq, self.tabs[at].view.as_ref());
                if !linked {
                    if let Some(view) = &self.tabs[at].view {
                        let _ = view.load_url(url);
                    }
                }
            }
            self.last_new_window_child = Some((source_id, id));
            if activate {
                self.active = at;
                // Anak aktif di grup terlipat membuka
                // lipatannya, hasilnya selalu terlihat
                // (Khonsu).
                if let Some(g) = self.tabs[at].group.clone() {
                    self.collapsed_groups.retain(|c| c != &g);
                }
                self.close_panel();
                self.layout(w, h);
                if let Some(view) = &self.tabs[at].view {
                    let _ = view.focus();
                }
            } else {
                // Tab latar (popunder lintas situs):
                // fokus dan tab aktif tidak berubah,
                // indeks aktif digeser bila sisipan di
                // kirinya, layout menyembunyikan dan
                // men-suspend tab baru ini.
                if at <= self.active {
                    self.active += 1;
                }
                self.layout(w, h);
            }
            self.save_session();
        }

        /// Keadaan menu "Buka di tab privat" buat tab aktif:
        /// hanya tab normal http/https yang webview-nya
        /// hidup yang "ok" (Hel); selain itu item menu
        /// nonaktif berlabel alasannya.
        fn open_private_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => open_private_state(tab.kind.as_str(), &tab.url, tab.view.is_some()),
                None => "invalid",
            }
        }

        /// Buka halaman tab aktif di tab privat baru dari
        /// menu (tanpa shortcut): tab asal tetap terbuka,
        /// yang ikut hanya URL terkonfirmasi (Urd) — judul
        /// dari host, zoom 100%, tidak bisu, tanpa grup/pin
        /// asal (Vali), dan sesi/riwayat/saran tidak
        /// disentuh; tab privat hasil tidak masuk sesi
        /// pulihan seperti tab privat lain. Hasil tepat di
        /// kanan tab asal (sesudah blok pin/grup asal bila
        /// perlu, lihat open_private_insert_index) dan
        /// langsung aktif (Skadi). Satu-satunya proses baru
        /// tab privat yang memang diminta user. Toast jujur
        /// privat bukan anonimitas (Uzume).
        fn open_private_active(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let en = self.store.settings.lang == "en";
            if self.open_private_state_active() != "ok" {
                native::show_toast(self.hwnd, &open_private_status_label(en, "unavailable"));
                return;
            }
            let Some(src) = self.tabs.get(self.active) else { return };
            let url = src.url.clone();
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let at = open_private_insert_index(self.active, &pinned, &groups);
            self.clear_suggestions();
            let id = self.next_id;
            self.next_id += 1;
            let adblock = TabAdblock::new(&url);
            self.license_explicit_open(&url, &adblock);
            let (view, ctx, data_dir) = self.make_view(
                window,
                id,
                Kind::Private,
                &url,
                w,
                h,
                None,
                adblock.clone(),
            );
            if let Some(view) = &view {
                let _ = view.zoom(1.0);
            }
            let title = host_of(&url).unwrap_or_else(|| url.clone());
            self.tabs.insert(at, Tab {
                id,
                kind: Kind::Private,
                title,
                url,
                view,
                ctx,
                data_dir,
                created: now_unix(),
                sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                last_active: Instant::now(),
                zoom: 1.0,
                skip_history_once: true,
                pinned: false,
                group: None,
                muted: false,
                busy: false,
                loading: false,
                crashed: false,
                scroll_y: 0.0,
                restore_scroll: false,
                favicon: None,
                favicon_origin: None,
                favicon_watermark: 0,
                adblock,
            });
            self.active = at;
            self.close_panel();
            self.layout(w, h);
            if let Some(view) = &self.tabs[at].view {
                let _ = view.focus();
            }
            self.save_session();
            native::show_toast(self.hwnd, &open_private_status_label(en, "opened"));
        }

        /// Keadaan menu "Buka di tab sekali pakai" buat tab
        /// aktif: tab normal dan privat http/https yang
        /// webview-nya hidup yang "ok" (Bragi/Hel); selain
        /// itu item menu nonaktif berlabel alasannya.
        fn open_disposable_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => {
                    open_disposable_state(tab.kind.as_str(), &tab.url, tab.view.is_some())
                }
                None => "invalid",
            }
        }

        /// Buka halaman tab aktif di tab sekali pakai baru
        /// dari menu (tanpa shortcut): boleh dari tab normal
        /// dan privat (Bragi), tab sumber tidak berubah dan
        /// yang ikut hanya alamat terkonfirmasi — judul dari
        /// origin (token query tidak masuk judul), zoom
        /// 100%, tidak bisu, tanpa pin/grup sumber (Frigg),
        /// cookie/sesi login sumber tidak terbawa karena
        /// folder datanya sendiri lewat make_view dan
        /// terhapus saat tab ditutup, hitung mundur snapshot
        /// pengaturan durasi saat tab dibuat (Hodr), dan
        /// tidak masuk riwayat/sesi/tab tertutup seperti tab
        /// sekali pakai lain (Guanyin). Posisi persis
        /// open_private_insert_index dan langsung aktif.
        /// Satu-satunya proses/renderer/fetch baru tab
        /// sekali pakai yang memang diminta user; tab tidur
        /// tidak dibangunkan. Toast jujur folder terhapus +
        /// hitung mundur berjalan (Hoenir).
        fn open_disposable_active(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let en = self.store.settings.lang == "en";
            if self.open_disposable_state_active() != "ok" {
                native::show_toast(self.hwnd, &open_disposable_status_label(en, "unavailable"));
                return;
            }
            let Some(src) = self.tabs.get(self.active) else { return };
            let url = src.url.clone();
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let at = open_private_insert_index(self.active, &pinned, &groups);
            self.clear_suggestions();
            let id = self.next_id;
            self.next_id += 1;
            let adblock = TabAdblock::new(&url);
            self.license_explicit_open(&url, &adblock);
            let (view, ctx, data_dir) = self.make_view(
                window,
                id,
                Kind::SekaliPakai,
                &url,
                w,
                h,
                None,
                adblock.clone(),
            );
            if let Some(view) = &view {
                let _ = view.zoom(1.0);
            }
            let title = site_origin(&url)
                .and_then(|origin| {
                    origin.split_once("://").map(|(_, host)| host.to_string())
                })
                .unwrap_or_else(|| host_of(&url).unwrap_or_else(|| "Tab sekali pakai".into()));
            self.tabs.insert(at, Tab {
                id,
                kind: Kind::SekaliPakai,
                title,
                url,
                view,
                ctx,
                data_dir,
                created: now_unix(),
                sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                last_active: Instant::now(),
                zoom: 1.0,
                skip_history_once: true,
                pinned: false,
                group: None,
                muted: false,
                busy: false,
                loading: false,
                crashed: false,
                scroll_y: 0.0,
                restore_scroll: false,
                favicon: None,
                favicon_origin: None,
                favicon_watermark: 0,
                adblock,
            });
            self.active = at;
            self.close_panel();
            self.layout(w, h);
            if let Some(view) = &self.tabs[at].view {
                let _ = view.focus();
            }
            self.save_session();
            native::show_toast(self.hwnd, &open_disposable_status_label(en, "opened"));
        }

        fn layout(&mut self, w: f64, h: f64) {
            let rect = self.content_rect(w, h);
            let alive: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
            self.layout_cache.retain(|id, _| alive.contains(id));
            for (i, tab) in self.tabs.iter().enumerate() {
                if let Some(view) = &tab.view {
                    let show = i == self.active && self.panel == Panel::None;
                    // Tab pemilik picture-in-picture dikecualikan
                    // dari perlakuan latar selama PiP aktif
                    // menurut status terakhir dari halaman:
                    // pindah tab boleh, PiP tetap jalan, jadi
                    // memorinya Normal dan tidak di-suspend.
                    let pip_owner = self.pip_tab == Some(tab.id);
                    let low = i != self.active && !pip_owner;
                    let suspend = false; // latar tidak dibekukan: media/chat tetap jalan, tidur idle yang melepas renderer
                    // Hanya terapkan saat keadaan berubah. Tick
                    // berkala yang memanggil set_visible/
                    // set_bounds/Resume ulang tiap detik membuat
                    // kursor tangan di atas link berkedip.
                    use windows_core::Interface;
                    let state = (
                        view.webview().as_raw() as usize,
                        show,
                        low,
                        suspend,
                        w.to_bits(),
                        h.to_bits(),
                    );
                    if self.layout_cache.get(&tab.id) == Some(&state) {
                        continue;
                    }
                    self.layout_cache.insert(tab.id, state);
                    let _ = view.set_visible(show);
                    // Tab latar: target memori Low WebView2, state
                    // tetap hidup tapi renderer melepas cache-nya.
                    let _ = view.set_memory_usage_level(if low {
                        MemoryUsageLevel::Low
                    } else {
                        MemoryUsageLevel::Normal
                    });
                    // Tab latar di-suspend beneran (TrySuspend):
                    // renderer dibekukan, state halaman tetap,
                    // RAM-nya dilepas. Tab aktif dan pemilik PiP
                    // dibangunkan/tidak dibekukan.
                    suspend_view(view, suspend);
                    if show {
                        let _ = view.set_bounds(rect);
                    }
                }
            }
        }

        /// Zoom buat tab yang menampilkan URL ini. Tab normal
        /// http/https mengikuti zoom tersimpan origin-nya di
        /// profil (tidak ada entri = 100%); tab privat dan sekali
        /// pakai tidak pernah membaca entri profil, zoom-nya
        /// zoom tab sendiri (fallback). URL bukan http/https
        /// (beranda/about/data/file) juga fallback. touch=true
        /// menandai entri paling baru dipakai dan menyimpan
        /// urutan LRU-nya; tab yang belum dibuka cukup peek.
        fn zoom_for_tab(&mut self, kind: Kind, url: &str, fallback: f64, touch: bool) -> f64 {
            if kind != Kind::Normal || site_origin(url).is_none() {
                return fallback;
            }
            let stored = if touch {
                self.store.settings.site_zoom_for(url)
            } else {
                self.store.settings.site_zoom_peek(url)
            };
            if touch && stored.is_some() {
                self.save_settings();
            }
            stored.unwrap_or(1.0)
        }

        fn activate(&mut self, window: &tao::window::Window, index: usize, w: f64, h: f64) {
            if index >= self.tabs.len() {
                return;
            }
            // Ganti tab menutup daftar saran tab sebelumnya
            // dan membatalkan persetujuan klik pertama
            // bookmark privat/sekali pakai (Hermod): kembali
            // ke tab itu sesudahnya mulai dari peringatan
            // lagi, bukan klik kedua.
            if index != self.active {
                self.private_bookmark_pending = None;
            }
            self.clear_suggestions();
            // Klik label grup terlipat (anggota pertamanya) atau
            // mengaktifkan anggota tersembunyi membuka lipatan
            // grup itu dulu, hasilnya selalu terlihat (Athena).
            if let Some(g) = self.tabs[index].group.clone() {
                self.collapsed_groups.retain(|c| c != &g);
            }
            if self.active < self.tabs.len() && self.active != index {
                self.tabs[self.active].last_active = Instant::now();
            }
            self.active = index;
            self.close_panel();
            self.tabs[index].last_active = Instant::now();
            if self.tabs[index].view.is_none() && self.tabs[index].url != HOME_URL {
                let (id, kind, url, reuse_dir) = {
                    let t = &self.tabs[index];
                    (t.id, t.kind, t.url.clone(), t.data_dir.clone())
                };
                // Tab tidur dibangunkan memakai zoom tersimpan
                // terbaru origin-nya, bukan snapshot sebelum tidur
                // (tab lain bisa saja mengubahnya). Privat/sekali
                // pakai tetap zoom tab-nya sendiri.
                let zoom = self.zoom_for_tab(kind, &url, self.tabs[index].zoom, true);
                self.tabs[index].zoom = zoom;
                let adblock = self.tabs[index].adblock.clone();
                // Bangun tab tidur adalah aksi eksplisit
                // user atas tabnya sendiri: dokumen
                // pertamanya dilisensikan bila domainnya
                // terblokir, bukan bangun jadi kosong.
                *adblock.allow_first_document.borrow_mut() = None;
                self.license_explicit_open(&url, &adblock);
                let (view, ctx, data_dir) =
                    self.make_view(window, id, kind, &url, w, h, reuse_dir, adblock);
                let tab = &mut self.tabs[index];
                tab.view = view;
                if tab.view.is_some() {
                    tab.crashed = false;
                    tab.loading = true;
                }
                if tab.ctx.is_none() {
                    tab.ctx = ctx;
                }
                if tab.data_dir.is_none() {
                    tab.data_dir = data_dir;
                }
                if let Some(view) = &tab.view {
                    let _ = view.zoom(tab.zoom);
                    apply_mute(view, tab.muted);
                }
            }
            self.layout(w, h);
            if self.tabs[index].url == HOME_URL {
                native::focus_addr(false);
            } else if let Some(view) = &self.tabs[index].view {
                let _ = view.focus();
            }
            self.save_session();
        }

        /// Pin/lepas pin tab aktif (Ctrl+Shift+P). Hanya tab
        /// normal bukan beranda yang bisa di-pin; tab privat,
        /// sekali pakai, dan beranda ditolak diam-diam. Tab
        /// ter-pin membentuk grup di kiri: pin masuk ujung grup,
        /// lepas pin mendarat tepat sesudah grup. Lepas pin
        /// selalu boleh, juga kalau tab ter-pin sudah pindah
        /// ke beranda.
        fn toggle_pin_active(&mut self, w: f64, h: f64) {
            let Some(tab) = self.tabs.get(self.active) else { return };
            if !tab.pinned && !can_pin_tab(tab.kind.as_str(), &tab.url) {
                return;
            }
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let at = if pinned[self.active] {
                unpin_insert_index(&pinned, self.active)
            } else {
                pin_insert_index(&pinned, self.active)
            };
            let mut tab = self.tabs.remove(self.active);
            tab.pinned = !tab.pinned;
            if tab.pinned {
                // Tab tersemat tidak bergrup (Athena/Hoenir).
                tab.group = None;
            }
            self.tabs.insert(at, tab);
            self.active = at;
            self.layout(w, h);
            self.save_session();
        }


        /// Geser tab aktif satu langkah (Ctrl+Shift+PageUp/
        /// PageDown dan menu): hanya urutan vec yang berubah,
        /// tab tidak dimuat ulang, tab tidur tidak bangun,
        /// nol proses/renderer baru (Athena/Skadi). Batas pin
        /// dan grup di move_tab_target; urutan baru masuk sesi
        /// lewat save_session seperti pin/grup.
        fn move_active_tab(&mut self, dir: i64, w: f64, h: f64) {
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let Some(at) = move_tab_target(&pinned, &groups, self.active, dir) else {
                return;
            };
            if at == self.active {
                return;
            }
            let tab = self.tabs.remove(self.active);
            self.tabs.insert(at.min(self.tabs.len()), tab);
            self.active = at;
            self.layout(w, h);
            self.save_session();
        }

        /// Bisukan/bunyikan tab aktif (Ctrl+M). Beranda ditolak
        /// tanpa membuat WebView2 baru; tab tidur cukup flag-nya
        /// dibalik dan diterapkan saat bangun, tidak dibangunkan.
        /// Muat ulang tab aktif (Ctrl+R/F5) dan hard reload
        /// lewati cache (Ctrl+Shift+R/Ctrl+F5, Athena/Bragi/
        /// Sigyn): hanya tab aktif yang webview-nya hidup,
        /// beranda native diam tanpa WebView2 baru, tab tidur
        /// latar tidak dibangunkan, nol proses baru. Reload
        /// tidak dicatat riwayat lagi (skip sekali, pola
        /// duplikat/pulihkan). Hard reload lewat DevTools
        /// Page.reload ignoreCache pada tab itu saja;
        /// Network.clearBrowserCache dilarang karena menghapus
        /// cache semua situs profil (Sigyn). CDP gagal jatuh
        /// ke reload biasa, bukan diam (Athena).
        /// Pemulihan crash WebView2 satu tab. Proses
        /// browser mati: webview dibuang, tab aktif
        /// dibangun ulang seketika dari URL tersimpan
        /// (environment baru lahir), tab latar dibangun
        /// ulang malas saat diaktifkan, jadi tidak ada
        /// badai proses. Renderer mati: muat ulang di
        /// webview sama. Lingkaran crash dibatasi
        /// MAX_AUTO_CRASH_RECOVERIES per 60 detik;
        /// selebihnya tab ditinggal tanpa webview dan
        /// Ctrl+R memulihkan manual. Log lokal hanya
        /// jenis + exit code, tanpa URL/judul.
        fn handle_process_failed(
            &mut self,
            window: &tao::window::Window,
            tab_id: u64,
            kind_code: i32,
            exit_code: i32,
            w: f64,
            h: f64,
        ) {
            append_debug_log(&format!(
                "process-failed tab {tab_id} {} exit {exit_code}",
                process_failed_name(kind_code)
            ));
            let Some(index) = self.tabs.iter().position(|t| t.id == tab_id)
            else {
                return;
            };
            let en = self.store.settings.lang == "en";
            let is_active = index == self.active;
            match process_failed_action(kind_code) {
                CrashAction::Ignore => {}
                CrashAction::Notify => {
                    if is_active {
                        native::show_toast(
                            self.hwnd,
                            crash_unresponsive_label(en),
                        );
                    }
                }
                action @ (CrashAction::Rebuild | CrashAction::Reload) => {
                    if self.tabs[index].view.is_none()
                        || self.tabs[index].url == HOME_URL
                    {
                        return;
                    }
                    let now = Instant::now();
                    self.crash_recoveries.retain(|(_, at)| {
                        now.duration_since(*at) < Duration::from_secs(60)
                    });
                    let recent = self
                        .crash_recoveries
                        .iter()
                        .filter(|(tab, _)| *tab == tab_id)
                        .count();
                    if !crash_recovery_allowed(recent) {
                        self.tabs[index].view = None;
                        self.tabs[index].loading = false;
                        self.tabs[index].crashed = true;
                        self.layout(w, h);
                        if is_active {
                            native::show_toast(
                                self.hwnd,
                                crash_loop_label(en),
                            );
                        }
                        return;
                    }
                    self.crash_recoveries.push((tab_id, now));
                    self.tabs[index].skip_history_once = true;
                    self.tabs[index].busy = false;
                    self.tabs[index].loading = true;
                    if action == CrashAction::Reload && !is_active {
                        // Tab latar tidak dibangunkan demi
                        // crash: webview dibuang, bangun
                        // malas saat tab diaktifkan.
                        self.tabs[index].view = None;
                        self.tabs[index].loading = false;
                        self.tabs[index].crashed = true;
                        self.layout(w, h);
                        return;
                    }
                    if action == CrashAction::Reload {
                        let reloaded = self.tabs[index]
                            .view
                            .as_ref()
                            .map(|view| view.reload().is_ok())
                            .unwrap_or(false);
                        if reloaded {
                            if is_active {
                                native::show_toast(
                                    self.hwnd,
                                    crash_recovered_label(en),
                                );
                            }
                            return;
                        }
                        // Muat ulang ditolak host: jatuh ke
                        // bangun ulang, bukan tab hitam.
                    }
                    // Bangun ulang: environment lama mati,
                    // ekstensi harus dipasang lagi di
                    // environment baru.
                    self.extensions_loaded = false;
                    if kind_code == 0 {
                        // Proses browser environment ini mati:
                        // context lama tidak dipakai lagi dan
                        // semua view sejenis ikut dibuang,
                        // bangun malas saat diaktifkan.
                        match self.tabs[index].kind {
                            Kind::Normal => self.shared_ctx = None,
                            Kind::Private => self.private_ctx = None,
                            Kind::SekaliPakai => {}
                        }
                        let kind = self.tabs[index].kind;
                        for tab in self.tabs.iter_mut() {
                            if tab.kind == kind {
                                tab.view = None;
                                tab.restore_scroll = tab.scroll_y > 0.0;
                            }
                        }
                    }
                    self.tabs[index].restore_scroll =
                        self.tabs[index].scroll_y > 0.0;
                    self.tabs[index].view = None;
                    if is_active {
                        self.activate(window, index, w, h);
                        if self.tabs[index].view.is_some() {
                            native::show_toast(
                                self.hwnd,
                                crash_recovered_label(en),
                            );
                        } else {
                            native::show_toast(
                                self.hwnd,
                                crash_loop_label(en),
                            );
                        }
                    } else {
                        self.layout(w, h);
                    }
                }
            }
        }

        fn reload_active(
            &mut self,
            window: &tao::window::Window,
            hard: bool,
            w: f64,
            h: f64,
        ) {
            // Tab aktif tanpa webview tapi beralamat
            // situs = tab crash yang pemulihan
            // otomatisnya berhenti: Ctrl+R membangun
            // ulang manual dan mereset batas lingkaran.
            let crashed = self.tabs.get(self.active).is_some_and(|tab| {
                tab.view.is_none() && tab.url != HOME_URL && !tab.url.is_empty()
            });
            if crashed {
                let index = self.active;
                let tab_id = self.tabs[index].id;
                self.crash_recoveries
                    .retain(|(tab, _)| *tab != tab_id);
                self.tabs[index].skip_history_once = true;
                self.activate(window, index, w, h);
                return;
            }
            let Some(tab) = self.tabs.get_mut(self.active) else { return };
            if !can_reload_tab(&tab.url, tab.view.is_some()) {
                return;
            }
            tab.skip_history_once = true;
            let Some(view) = tab.view.as_ref() else { return };
            if hard && hard_reload_view(view) {
                return;
            }
            let _ = view.reload();
        }

        /// Hentikan muatan tab aktif (Esc/menu): Stop tingkat
        /// WebView2 memutus muatan halaman ini saja, unduhan
        /// berkas eksplisit tetap jalan (Hermod), url/judul
        /// dan riwayat tidak berubah (Athena), beranda dan
        /// tab tidur tidak disentuh, nol proses baru.
        fn stop_active(&mut self) {
            let Some(tab) = self.tabs.get(self.active) else { return };
            if !can_stop_tab(&tab.url, tab.view.is_some()) {
                return;
            }
            if let Some(view) = &tab.view {
                unsafe {
                    let _ = view.webview().Stop();
                }
            }
        }

        /// Mundur/maju riwayat tab aktif (Alt+Left/Alt+Right
        /// dan tombol toolbar, satu jalur yang sama,
        /// Athena/Hel/Skadi): hanya tab aktif yang webview-nya
        /// hidup, beranda native diam tanpa WebView2 baru, tab
        /// tidur latar tidak dibangunkan, nol proses baru. Di
        /// ujung riwayat go_back/go_forward gagal diam-diam.
        /// Privat dan sekali pakai bergerak di riwayatnya
        /// sendiri; pintasan ini tidak menulis sesi/riwayat.
        fn history_nav_active(&mut self, back: bool) {
            let Some(tab) = self.tabs.get(self.active) else { return };
            if !can_history_nav_tab(&tab.url, tab.view.is_some()) {
                return;
            }
            if let Some(view) = &tab.view {
                let _ = if back { view.go_back() } else { view.go_forward() };
            }
        }

        /// Salin alamat tab aktif (Ctrl+Shift+C/menu, Athena/
        /// Set): URL committed persis ke clipboard Windows.
        /// Webview hidup ditanya Source-nya (sesudah redirect),
        /// bukan draft kolom alamat; tab tidur memakai URL
        /// tersimpannya tanpa dibangunkan dan nol proses baru.
        /// Tab privat dan sekali pakai boleh disalin karena
        /// tindakan sadar user, tapi salin tidak menulis URL
        /// ke riwayat, sesi, atau log. Beranda native dan URL
        /// internal tidak menyalin apa-apa, clipboard lama
        /// tidak ditimpa. Berhasil: toast singkat chrome
        /// native, hilang sendiri tanpa dialog/WebView2 baru.
        fn active_is_private(&self) -> bool {
            self.tabs
                .get(self.active)
                .map(|t| t.kind != Kind::Normal)
                .unwrap_or(false)
        }

        fn copy_address_active(&self) {
            let Some(tab) = self.tabs.get(self.active) else { return };
            let candidate = tab
                .view
                .as_ref()
                .and_then(|view| view.url().ok())
                .unwrap_or_else(|| tab.url.clone());
            let Some(url) = copyable_address(&candidate) else { return };
            if native::copy_to_clipboard(self.hwnd, &url, self.active_is_private()) {
                native::show_toast(
                    self.hwnd,
                    if self.store.settings.lang == "en" {
                        "Address copied"
                    } else {
                        "Alamat tersalin"
                    },
                );
            }
        }

        /// Keadaan menu "Salin judul dan alamat" tab aktif
        /// buat label menu: dari alamat tab di memori, jadi
        /// tab tidur yang alamatnya sah tetap ok tanpa
        /// dibangunkan.
        fn copy_title_address_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => copy_title_address_state(&tab.url),
                None => "invalid",
            }
        }

        /// Salin judul dan alamat tab aktif (menu saja, tanpa
        /// shortcut): dua baris, judul bersih lalu alamat
        /// persis apa adanya termasuk query/fragment, lewat
        /// jalur clipboard in-process yang sama dengan salin
        /// alamat. Judul kosong menyalin alamat saja. Judul
        /// dan alamat diambil dari memori tab (webview hidup
        /// ditanya Source-nya sesudah redirect, seperti salin
        /// alamat), tab tidur tidak dibangunkan, nol proses/
        /// renderer/fetch baru. Tab privat dan sekali pakai
        /// boleh menyalin atas klik eksplisit ini, tapi hasil
        /// salinan tidak dicatat ke riwayat, sesi, log, atau
        /// disk apa pun. Beranda dan alamat internal tidak
        /// menyalin apa-apa (item menu nonaktif beralasan);
        /// kegagalan clipboard dilaporkan jujur lewat toast
        /// tanpa memuat judul/alamat.
        fn copy_title_address_active(&self) {
            let en = self.store.settings.lang == "en";
            let Some(tab) = self.tabs.get(self.active) else { return };
            let candidate = tab
                .view
                .as_ref()
                .and_then(|view| view.url().ok())
                .unwrap_or_else(|| tab.url.clone());
            let Some(text) = copy_title_address_text(&tab.title, &candidate) else {
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Failed to copy title and address"
                    } else {
                        "Gagal menyalin judul dan alamat"
                    },
                );
                return;
            };
            let title_included = !clean_copy_title(&tab.title).is_empty();
            if native::copy_to_clipboard(self.hwnd, &text, self.active_is_private()) {
                native::show_toast(
                    self.hwnd,
                    match (en, title_included) {
                        (true, true) => "Title and address copied. Check before sharing.",
                        (false, true) => "Judul dan alamat disalin. Periksa sebelum membagikan.",
                        (true, false) => "Address copied",
                        (false, false) => "Alamat tersalin",
                    },
                );
            } else {
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Failed to copy title and address"
                    } else {
                        "Gagal menyalin judul dan alamat"
                    },
                );
            }
        }

        /// Keadaan menu "Salin alamat bersih" tab aktif
        /// buat label menu: dari alamat tab di memori, jadi
        /// tab tidur http/https tetap ok tanpa dibangunkan.
        fn copy_clean_address_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => clean_address_state(&tab.url),
                None => "invalid",
            }
        }

        /// Salin alamat bersih tab aktif (menu saja, tanpa
        /// shortcut): URL committed http/https tanpa
        /// parameter pelacak (logic::clean_address, string
        /// mentah, parameter lain/urutan/encoding/fragment
        /// dipertahankan) ke clipboard Windows lewat jalur
        /// in-process yang sama dengan salin alamat. Tab
        /// tidur memakai URL tersimpannya tanpa dibangunkan,
        /// nol proses/renderer/fetch baru. Tab privat dan
        /// sekali pakai boleh menyalin atas klik eksplisit
        /// ini; hasil hanya diproses di memori lalu ditulis
        /// sekali ke clipboard sistem, tidak dicatat ke
        /// riwayat, sesi, log, atau disk apa pun (skadi).
        /// Beranda dan alamat bukan http/https tidak
        /// menyalin apa-apa (item menu nonaktif beralasan),
        /// clipboard lama tidak ditimpa. Toast menyebut
        /// jumlah parameter pelacak yang dibuang (frigg);
        /// kegagalan clipboard dilaporkan jujur tanpa
        /// memuat alamatnya.
        fn copy_clean_address_active(&self) {
            let en = self.store.settings.lang == "en";
            let Some(tab) = self.tabs.get(self.active) else { return };
            let candidate = tab
                .view
                .as_ref()
                .and_then(|view| view.url().ok())
                .unwrap_or_else(|| tab.url.clone());
            let Some((clean, removed)) = clean_address(&candidate) else {
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Failed to copy clean address"
                    } else {
                        "Gagal menyalin alamat bersih"
                    },
                );
                return;
            };
            if native::copy_to_clipboard(self.hwnd, &clean, self.active_is_private()) {
                native::show_toast(self.hwnd, &clean_address_toast(removed, en));
            } else {
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Failed to copy clean address"
                    } else {
                        "Gagal menyalin alamat bersih"
                    },
                );
            }
        }

        /// Keadaan menu "Salin tautan Markdown bersih" tab aktif
        /// buat label menu: dari alamat tab di memori, jadi
        /// tab tidur http/https tetap ok tanpa dibangunkan.
        fn copy_markdown_link_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => markdown_link_state(&tab.url),
                None => "invalid",
            }
        }

        /// Salin tautan Markdown bersih tab aktif (menu saja, tanpa
        /// shortcut): `[judul](alamat bersih)` ke clipboard
        /// Windows lewat jalur in-process yang sama dengan
        /// salin alamat bersih (logic::markdown_link_text,
        /// inti clean_address yang sama, judul di-escape,
        /// userinfo dibuang). Judul dan alamat diambil dari
        /// memori tab (webview hidup ditanya Source-nya
        /// sesudah redirect, seperti salin alamat bersih),
        /// tab tidur memakai judul dan URL tersimpannya
        /// tanpa dibangunkan, nol proses/renderer/fetch
        /// baru. Tab privat dan sekali pakai boleh menyalin
        /// atas klik eksplisit ini (surtur); hasil hanya
        /// diproses di memori lalu ditulis sekali ke
        /// clipboard sistem, tidak dicatat ke riwayat, sesi,
        /// log, atau disk apa pun, dan riwayat clipboard
        /// sistem operasi di luar kendali Hampa. Beranda dan
        /// alamat bukan http/https tidak menyalin apa-apa
        /// (item menu nonaktif beralasan), clipboard lama
        /// tidak ditimpa. Toast tidak memuat judul/alamat
        /// aslinya (forseti); kegagalan clipboard dilaporkan
        /// jujur tanpa salinan cadangan ke berkas.
        fn copy_markdown_link_active(&self) {
            let en = self.store.settings.lang == "en";
            let Some(tab) = self.tabs.get(self.active) else { return };
            let candidate = tab
                .view
                .as_ref()
                .and_then(|view| view.url().ok())
                .unwrap_or_else(|| tab.url.clone());
            let Some(text) = markdown_link_text(&tab.title, &candidate) else {
                native::show_toast(self.hwnd, markdown_link_failure_toast(en));
                return;
            };
            let title_included = !clean_copy_title(&tab.title).is_empty();
            if native::copy_to_clipboard(self.hwnd, &text, self.active_is_private()) {
                native::show_toast(self.hwnd, markdown_link_toast(title_included, en));
            } else {
                native::show_toast(self.hwnd, markdown_link_failure_toast(en));
            }
        }

        /// Keadaan menu "Salin semua tautan tab sebagai
        /// Markdown" buat label menu: dari jumlah tab
        /// normal http/https di memori, jadi tab tersemat,
        /// tidur, dan grup terlipat ikut terhitung tanpa
        /// dibangunkan, sedangkan privat/sekali pakai,
        /// beranda, dan alamat non-web tidak (pangu,
        /// fengbo, idun).
        fn copy_all_markdown_links_state(&self) -> &'static str {
            let eligible = self
                .tabs
                .iter()
                .filter(|tab| all_tabs_markdown_eligible(tab.kind.as_str(), &tab.url))
                .count();
            all_tabs_markdown_state(eligible)
        }

        /// Salin semua tautan tab sebagai Markdown (menu
        /// saja, tanpa shortcut): daftar "- [judul](alamat
        /// bersih)" semua tab normal http/https persis
        /// urutan tampil, termasuk tersemat, tidur, dan
        /// grup terlipat, lewat jalur clipboard in-process
        /// yang sama dengan salin tautan Markdown tunggal
        /// (logic::all_tabs_markdown_text, inti alamat
        /// bersih yang sama, duplikat dipertahankan).
        /// Judul dan alamat diambil dari memori tab
        /// (webview hidup ditanya Source-nya sesudah
        /// redirect, seperti salin tunggal), tab tidur
        /// memakai judul dan URL tersimpannya tanpa
        /// dibangunkan, nol proses/renderer/fetch baru.
        /// Tab privat dan sekali pakai, beranda, dan
        /// alamat non-web dilewati seluruhnya; toast hanya
        /// menyebut jumlah tersalin dan dilewati digabung,
        /// tanpa judul atau alamat, supaya tab privat
        /// tidak bocor (pangu, fengbo). Lebih dari 200 tab
        /// web atau payload lebih dari 512 KiB ditolak
        /// utuh dan clipboard lama tidak diubah (idun).
        /// Hasil hanya diproses di memori lalu ditulis
        /// sekali ke clipboard sistem, tidak dicatat ke
        /// riwayat, sesi, log, atau disk apa pun;
        /// kegagalan clipboard dilaporkan jujur tanpa
        /// jumlah sukses dan tanpa salinan cadangan.
        fn copy_all_markdown_links(&self) {
            let en = self.store.settings.lang == "en";
            let owned: Vec<(&'static str, String, String)> = self
                .tabs
                .iter()
                .map(|tab| {
                    let candidate = tab
                        .view
                        .as_ref()
                        .and_then(|view| view.url().ok())
                        .unwrap_or_else(|| tab.url.clone());
                    (tab.kind.as_str(), tab.title.clone(), candidate)
                })
                .collect();
            let refs: Vec<MarkdownTabRef> = owned
                .iter()
                .map(|(kind, title, url)| MarkdownTabRef { kind, title, url })
                .collect();
            match all_tabs_markdown_text(&refs) {
                Ok(hasil) => {
                    if native::copy_to_clipboard(self.hwnd, &hasil.text, false) {
                        native::show_toast(
                            self.hwnd,
                            &all_tabs_markdown_toast(hasil.copied, hasil.skipped, en),
                        );
                    } else {
                        native::show_toast(self.hwnd, all_tabs_markdown_failure_toast(en));
                    }
                }
                Err(error) => {
                    native::show_toast(self.hwnd, &all_tabs_markdown_limit_toast(&error, en));
                }
            }
        }

        /// Buang isi panel QR dari memori: matriks dan
        /// alamat bersihnya tidak tinggal sesudah panel
        /// tutup/diganti (hel).
        fn clear_qr(&mut self) {
            self.qr_tab = None;
            self.qr_address.clear();
            self.qr_code = None;
        }

        /// Keadaan menu QR tab aktif buat label menu: dari
        /// alamat tab di memori, jadi tab tidur http/https
        /// tetap ok tanpa dibangunkan (uzume); privat dan
        /// sekali pakai boleh (hel).
        fn qr_menu_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => qr_menu_state(&tab.url, tab.kind.as_str()),
                None => "invalid",
            }
        }

        /// Tampilkan QR alamat tab aktif (menu saja, tanpa
        /// shortcut): alamat committed http/https dibersihkan
        /// sama persis menu salin alamat bersih (forseti),
        /// di-encode lokal offline mode
        /// byte koreksi error M, lalu panel native kartu
        /// putih menampilkannya beserta alamat dan
        /// peringatan pemindaian. Tab tidur memakai URL
        /// tersimpannya tanpa dibangunkan, nol proses,
        /// renderer, dan fetch baru. Tab privat dan sekali
        /// pakai boleh atas klik eksplisit ini; matriks
        /// hanya bitmap memori selama panel terbuka, tanpa
        /// jejak disk, riwayat, sesi, atau log (hel).
        /// Beranda/skema lain tidak membuka panel (item
        /// menu nonaktif beralasan); alamat terlalu panjang
        /// ditolak jujur lewat toast, tidak ada QR terpotong
        /// (pangu).
        fn open_qr_address(&mut self) {
            let en = self.store.settings.lang == "en";
            let Some(tab) = self.tabs.get(self.active) else { return };
            let (id, candidate) = (
                tab.id,
                tab.view
                    .as_ref()
                    .and_then(|view| view.url().ok())
                    .unwrap_or_else(|| tab.url.clone()),
            );
            let Some((clean, code)) = qr_encode_address(&candidate) else {
                let too_long = qr_address(&candidate)
                    .map(|clean| {
                        clean.len() > QR_ADDRESS_MAX_BYTES
                            || qr_encode_bytes(clean.as_bytes()).is_none()
                    })
                    .unwrap_or(false);
                native::show_toast(self.hwnd, qr_failure_toast(too_long, en));
                return;
            };
            self.dismiss_permission_asks();
            self.clear_tab_search();
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.clear_suggestions();
            self.clear_reader();
            self.clear_site_info();
            self.qr_tab = Some(id);
            self.qr_address = clean;
            self.qr_code = Some(code);
            self.panel = Panel::QrAddress;
            native::focus_main(self.hwnd);
        }

        /// Tempel dan jalan (Ctrl+Shift+V/menu, Athena/Baldur/
        /// Surtur): baca teks clipboard Windows, klasifikasikan
        /// persis address bar, buka tab baru tepat sesudah tab
        /// aktif. Jenis mengikuti tab aktif: privat tetap
        /// privat, sekali pakai dapat folder barunya sendiri
        /// lewat make_view, beranda jadi normal, tab ter-pin
        /// tidak ikut ter-pin. Grup mengikuti paste_go_insert.
        /// Clipboard kosong/bukan teks/tidak terbaca/terlalu
        /// besar: diam, tidak ada tab, clipboard tidak diubah.
        /// Skema berbahaya ditolak dengan toast, tidak jadi
        /// pencarian. Baris panjang dipotong dengan toast.
        /// Riwayat seperti navigasi biasa (skip_history_once
        /// false; privat/sekali pakai memang tidak dicatat
        /// jalur Loaded), isi clipboard mentah tidak ditulis
        /// ke log.
        fn paste_go_active(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let Some(text) = native::read_clipboard_text(self.hwnd) else { return };
            let lang_en = self.store.settings.lang == "en";
            let (url, truncated) =
                match paste_go_target(&text, &self.store.settings.search_engine) {
                    PasteGo::Empty => return,
                    PasteGo::UnsupportedScheme => {
                        native::show_toast(
                            self.hwnd,
                            if lang_en { "Unsupported scheme" } else { "Skema tidak didukung" },
                        );
                        return;
                    }
                    PasteGo::Open { url, truncated } => (url, truncated),
                };
            let Some(src) = self.tabs.get(self.active) else { return };
            // Beranda normal jadi tab normal; tab privat/sekali
            // pakai yang lagi di beranda tetap jenisnya, batas
            // privat tidak menyeberang cuma karena di beranda.
            let kind = if src.url == HOME_URL && src.kind == Kind::Normal {
                Kind::Normal
            } else {
                src.kind
            };
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let (at, group) =
                paste_go_insert(self.active, &pinned, &groups, &self.collapsed_groups);
            let zoom = self.zoom_for_tab(kind, &url, 1.0, true);
            let id = self.next_id;
            self.next_id += 1;
            let adblock = TabAdblock::new(&url);
            let (view, ctx, data_dir) =
                self.make_view(window, id, kind, &url, w, h, None, adblock.clone());
            if let Some(view) = &view {
                let _ = view.zoom(zoom);
            }
            let title = if url == HOME_URL {
                "Tab baru".to_string()
            } else {
                host_of(&url).unwrap_or_else(|| url.clone())
            };
            self.tabs.insert(at, Tab {
                id,
                kind,
                title,
                url,
                view,
                ctx,
                data_dir,
                created: now_unix(),
                sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                last_active: Instant::now(),
                zoom,
                skip_history_once: false,
                pinned: false,
                group,
                muted: false,
                busy: false,
                loading: false,
                crashed: false,
                scroll_y: 0.0,
                restore_scroll: false,
                favicon: None,
                favicon_origin: None,
                favicon_watermark: 0,
                adblock,
            });
            self.active = at;
            self.close_panel();
            self.layout(w, h);
            if self.tabs[at].url == HOME_URL {
                native::focus_addr(false);
            } else if let Some(view) = &self.tabs[at].view {
                let _ = view.focus();
            }
            self.save_session();
            if truncated {
                native::show_toast(
                    self.hwnd,
                    if lang_en {
                        "Clipboard text truncated"
                    } else {
                        "Teks clipboard dipotong"
                    },
                );
            }
        }

        /// Lihat sumber halaman (Ctrl+U/menu): tab baru tepat
        /// sesudah tab aktif berisi view-source:<url committed
        /// tab aktif>. Hanya http/https committed yang boleh;
        /// beranda, about:blank, URL internal, data:,
        /// javascript:, file:, blob:, vbscript:, dan yang sudah
        /// view-source: ditolak dengan toast singkat, tab tidak
        /// berubah, beranda tidak memulai WebView2 baru. Jenis
        /// mengikuti tab aktif: privat tetap privat, sekali
        /// pakai dapat folder barunya sendiri lewat make_view,
        /// pin tidak ikut ter-pin, grup mengikuti paste_go_insert
        /// (grup terlipat tab sumber di luar grup). Muat sumber
        /// tidak dicatat kunjungan baru (skip_history_once,
        /// pola duplikat tab); privat/sekali pakai memang tidak
        /// tercatat. Tab tidur tidak dibangunkan, nol proses
        /// baru di luar renderer tab sumber itu sendiri, URL
        /// sangat panjang tidak dipotong.
        fn view_source_active(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let Some(src) = self.tabs.get(self.active) else { return };
            // URL committed persis (sesudah redirect), bukan
            // draft kolom alamat; tab tidur memakai URL
            // tersimpannya tanpa dibangunkan (pola salin alamat).
            let candidate = src
                .view
                .as_ref()
                .and_then(|view| view.url().ok())
                .unwrap_or_else(|| src.url.clone());
            let Some(url) = view_source_target(&candidate) else {
                native::show_toast(
                    self.hwnd,
                    if self.store.settings.lang == "en" {
                        "Source unavailable"
                    } else {
                        "Sumber tidak tersedia"
                    },
                );
                return;
            };
            let (kind, zoom_src, muted) = (src.kind, src.zoom, src.muted);
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let (at, group) =
                paste_go_insert(self.active, &pinned, &groups, &self.collapsed_groups);
            // Tab sumber mewarisi zoom tab asalnya; origin
            // view-source: tidak punya entri zoom tersimpan.
            let zoom = self.zoom_for_tab(kind, &url, zoom_src, true);
            let id = self.next_id;
            self.next_id += 1;
            let adblock = TabAdblock::new(&url);
            let (view, ctx, data_dir) =
                self.make_view(window, id, kind, &url, w, h, None, adblock.clone());
            if let Some(view) = &view {
                let _ = view.zoom(zoom);
                apply_mute(view, muted);
            }
            let title = host_of(&url).unwrap_or_else(|| url.clone());
            self.tabs.insert(at, Tab {
                id,
                kind,
                title,
                url,
                view,
                ctx,
                data_dir,
                created: now_unix(),
                sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                last_active: Instant::now(),
                zoom,
                skip_history_once: true,
                pinned: false,
                group,
                muted,
                busy: false,
                loading: false,
                crashed: false,
                scroll_y: 0.0,
                restore_scroll: false,
                favicon: None,
                favicon_origin: None,
                favicon_watermark: 0,
                adblock,
            });
            self.active = at;
            self.close_panel();
            self.layout(w, h);
            if let Some(view) = &self.tabs[at].view {
                let _ = view.focus();
            }
            self.save_session();
        }

        fn toggle_mute_active(&mut self) {
            let Some(tab) = self.tabs.get_mut(self.active) else { return };
            if tab.url == HOME_URL {
                return;
            }
            tab.muted = !tab.muted;
            if let Some(view) = &tab.view {
                apply_mute(view, tab.muted);
            }
            self.save_session();
        }

        /// Buat grup bernama dari tab aktif (Ctrl+Shift+G /
        /// menu). Nama otomatis "Grup N" terkecil yang belum
        /// dipakai; tab tidak berpindah dan tidak ada proses
        /// atau renderer baru, tab tidur tetap tidur.
        fn new_group_active(&mut self, w: f64, h: f64) {
            let Some(tab) = self.tabs.get(self.active) else { return };
            if !can_group_tab(tab.kind.as_str(), &tab.url, tab.pinned) {
                return;
            }
            let existing: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let Some(nama) = new_group_name(&existing) else { return };
            self.tabs[self.active].group = Some(nama);
            self.layout(w, h);
            self.save_session();
        }

        /// Masukkan tab aktif ke grup yang sudah ada: tab
        /// berpindah sesudah anggota terakhir grup itu supaya
        /// anggota bersebelahan; keadaan tidur tidak berubah.
        fn join_group_active(&mut self, target: &str, w: f64, h: f64) {
            let Some(tab) = self.tabs.get(self.active) else { return };
            if !can_group_tab(tab.kind.as_str(), &tab.url, tab.pinned) {
                return;
            }
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let at = group_join_index(&groups, self.active, target);
            let mut tab = self.tabs.remove(self.active);
            tab.group = Some(target.to_string());
            let at = at.min(self.tabs.len());
            self.tabs.insert(at, tab);
            self.active = at;
            self.collapsed_groups.retain(|c| c != target);
            self.layout(w, h);
            self.save_session();
        }

        /// Ganti nama grup tab aktif. Nama bentrok, kosong,
        /// atau berkarakter kontrol ditolak tanpa mengubah
        /// apa pun (rename_tab_group); grup terlipat ikut
        /// berganti nama, tab tidur tidak dibangunkan, nol
        /// proses/renderer baru.
        fn rename_group_active(&mut self, old: &str, new_raw: &str, w: f64, h: f64) {
            let aktif = self
                .tabs
                .get(self.active)
                .and_then(|t| t.group.clone());
            if aktif.as_deref() != Some(old) {
                return;
            }
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let Some((baru, lipat)) =
                rename_tab_group(&groups, &self.collapsed_groups, old, new_raw)
            else {
                return;
            };
            for (tab, g) in self.tabs.iter_mut().zip(baru) {
                tab.group = g;
            }
            self.collapsed_groups = lipat;
            self.layout(w, h);
            self.save_session();
        }

        /// Keluarkan tab aktif dari grupnya, tetap di posisi.
        /// Grup yang tab terakhirnya keluar hilang sendiri
        /// karena grup hanya label di tab anggotanya.
        fn leave_group_active(&mut self, w: f64, h: f64) {
            let Some(tab) = self.tabs.get_mut(self.active) else { return };
            if tab.group.take().is_none() {
                return;
            }
            self.prune_collapsed();
            self.layout(w, h);
            self.save_session();
        }

        /// Bubarkan grup tab aktif: label hilang, semua
        /// anggota tetap terbuka di urutan yang sama.
        fn dissolve_group_active(&mut self, w: f64, h: f64) {
            let Some(nama) = self
                .tabs
                .get(self.active)
                .and_then(|t| t.group.clone())
            else {
                return;
            };
            for tab in self.tabs.iter_mut() {
                if tab.group.as_deref() == Some(nama.as_str()) {
                    tab.group = None;
                }
            }
            self.prune_collapsed();
            self.layout(w, h);
            self.save_session();
        }

        /// Lipat/buka lipatan grup tab aktif (Ctrl+Shift+L /
        /// menu). Melipat menyembunyikan anggota selain label
        /// pertama tanpa membangunkan tab tidur dan tanpa
        /// proses baru; tab aktif di dalam grup fokusnya pindah
        /// ke tab terlihat terdekat kanan grup, kalau tidak ada
        /// ke kiri. Tidak ada tab terlihat di luar grup: lipat
        /// ditolak, tab aktif tidak boleh hilang dari tab bar.
        fn toggle_collapse_active(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let Some(nama) = self
                .tabs
                .get(self.active)
                .and_then(|t| t.group.clone())
            else {
                return;
            };
            if self.collapsed_groups.contains(&nama) {
                self.collapsed_groups.retain(|c| c != &nama);
                self.layout(w, h);
                self.save_session();
                return;
            }
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let mut calon = self.collapsed_groups.clone();
            calon.push(nama.clone());
            let tampil = visible_tab_indices(&groups, &calon);
            // Label grup sendiri tidak dihitung tab terlihat
            // buat fokus: harus ada tab lain di luar grup.
            let luar: Vec<usize> = tampil
                .into_iter()
                .filter(|i| self.tabs[*i].group.as_deref() != Some(nama.as_str()))
                .collect();
            if luar.is_empty() {
                return;
            }
            self.collapsed_groups.push(nama.clone());
            let aktif_di_grup =
                self.tabs[self.active].group.as_deref() == Some(nama.as_str());
            if aktif_di_grup {
                let kanan = luar.iter().copied().find(|i| *i > self.active);
                let tujuan = kanan.or_else(|| luar.last().copied()).unwrap();
                self.activate(window, tujuan, w, h);
            } else {
                self.layout(w, h);
                self.save_session();
            }
        }

        /// Tutup semua tab grup tab aktif (menu), termasuk
        /// anggota terlipat. Target dibuang kanan ke kiri tanpa
        /// mengaktifkan apa pun di tengah, jadi tab tidur tidak
        /// bangun dan nol proses baru; anggota masuk tumpukan
        /// pulihkan dan pulih sebagai tab biasa karena grupnya
        /// sudah hilang (Athena, beda usul Freya menghidupkan
        /// nama grup). Fokus tab luar grup terdekat kanan lalu
        /// kiri; tidak ada tab lain: beranda native baru tanpa
        /// WebView2.
        fn close_group_active(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let Some(nama) = self
                .tabs
                .get(self.active)
                .and_then(|t| t.group.clone())
            else {
                return;
            };
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let (targets, fokus) = close_group_plan(&groups, self.active, &nama);
            if targets.is_empty() {
                return;
            }
            let fokus_id = fokus.and_then(|i| self.tabs.get(i)).map(|t| t.id);
            // Tangkap grup utuh sebelum ditutup (urutan kiri ke
            // kanan, hanya tab yang boleh dipulihkan) supaya
            // bisa dipulihkan sebagai grup, bukan tab lepas.
            let mut members: Vec<ClosedTab> = Vec::new();
            let mut active_offset = 0usize;
            for (i, t) in self.tabs.iter().enumerate() {
                if t.group.as_deref() == Some(nama.as_str())
                    && can_reopen_tab(t.kind.as_str(), &t.url)
                {
                    if i == self.active {
                        active_offset = members.len();
                    }
                    members.push(ClosedTab {
                        title: t.title.clone(),
                        url: t.url.clone(),
                        zoom: t.zoom,
                        index: i,
                        muted: t.muted,
                        group: Some(nama.clone()),
                    });
                }
            }
            let first_index = members.first().map(|m| m.index).unwrap_or(self.active);
            let closed_before = self.closed.len();
            for index in targets {
                self.remove_tab_at(index);
            }
            // Anggota grup tidak dobel di tumpukan tab lepas:
            // pulihnya lewat grup utuh saja.
            self.closed.truncate(closed_before);
            if !members.is_empty() {
                self.closed_groups.push(ClosedGroup {
                    name: nama.clone(),
                    tabs: members,
                    index: first_index,
                    active_offset,
                });
                if self.closed_groups.len() > MAX_CLOSED_GROUPS {
                    self.closed_groups.remove(0);
                }
            }
            self.prune_collapsed();
            if self.tabs.is_empty() {
                self.new_tab(window, Kind::Normal, HOME_URL, w, h, true);
                return;
            }
            let pos = fokus_id
                .and_then(|id| self.tabs.iter().position(|t| t.id == id))
                .unwrap_or_else(|| self.active.min(self.tabs.len() - 1));
            self.activate(window, pos, w, h);
            self.save_session();
        }

        /// Bersihkan keadaan lipat grup yang sudah tidak punya
        /// anggota (bubarkan/keluar/tutup anggota terakhir).
        fn prune_collapsed(&mut self) {
            let groups: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            self.collapsed_groups =
                sanitize_collapsed_groups(&self.collapsed_groups.clone(), &groups);
        }

        /// Pulihkan grup tertutup terakhir utuh (menu saja,
        /// tanpa shortcut baru, Fengbo): tab kembali tidur
        /// tanpa renderer/proses baru (Daikoku/Agni), hanya
        /// tab aktif asal yang dibangunkan lewat activate;
        /// posisi asal sesudah grup pin (Amaterasu), nama
        /// sama dengan grup terbuka dapat akhiran pulihan
        /// (Agni), toast nama + jumlah aktual (Bixia).
        fn restore_closed_group(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let Some(closed) = self.closed_groups.pop() else { return };
            let en = self.store.settings.lang == "en";
            let existing: Vec<String> = self
                .tabs
                .iter()
                .filter_map(|t| t.group.clone())
                .collect();
            let name = restored_group_name(&existing, &closed.name, en);
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let at = reopen_insert_index(closed.index, self.tabs.len(), &pinned);
            let count = closed.tabs.len();
            for (offset, member) in closed.tabs.into_iter().enumerate() {
                let zoom = self.zoom_for_tab(Kind::Normal, &member.url, member.zoom, true);
                let id = self.next_id;
                self.next_id += 1;
                let adblock = TabAdblock::new(&member.url);
                self.tabs.insert(at + offset, Tab {
                    id,
                    kind: Kind::Normal,
                    title: member.title,
                    url: member.url,
                    view: None,
                    ctx: None,
                    data_dir: None,
                    created: now_unix(),
                    sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                    last_active: Instant::now(),
                    zoom,
                    skip_history_once: true,
                    pinned: false,
                    group: Some(name.clone()),
                    muted: member.muted,
                    busy: false,
                loading: false,
                crashed: false,
                    scroll_y: 0.0,
                    restore_scroll: false,
                    favicon: None,
                    favicon_origin: None,
                    favicon_watermark: 0,
                    adblock,
                });
            }
            self.collapsed_groups.retain(|c| c != &name);
            let target = (at + closed.active_offset).min(self.tabs.len() - 1);
            self.close_panel();
            self.activate(window, target, w, h);
            self.save_session();
            native::show_toast(self.hwnd, &restored_group_toast(&name, count, en));
        }

        /// Pulihkan tab tertutup terakhir (Ctrl+Shift+T) di
        /// posisi asalnya dengan judul dan zoom yang sama.
        /// Muat ulangnya tidak dicatat sebagai kunjungan baru.
        fn reopen_closed_tab(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let Some(closed) = self.closed.pop() else { return };
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let mut at = reopen_insert_index(closed.index, self.tabs.len(), &pinned);
            // Pulihkan tab grup kembali ke grupnya bila grup
            // masih ada, mendarat sesudah anggota terakhir;
            // grup sudah bubar: tab biasa (Athena/Hoenir).
            let group = closed.group.clone().filter(|g| {
                self.tabs.iter().any(|t| t.group.as_deref() == Some(g.as_str()))
            });
            if let Some(g) = &group {
                if let Some(last) = self
                    .tabs
                    .iter()
                    .rposition(|t| t.group.as_deref() == Some(g.as_str()))
                {
                    at = (last + 1).max(pinned_count(&pinned).min(self.tabs.len()));
                }
            }
            // Pulihkan mengikuti zoom origin-nya yang tersimpan
            // sekarang; snapshot zoom tab tertutup hanya buat URL
            // bukan http/https.
            let zoom = self.zoom_for_tab(Kind::Normal, &closed.url, closed.zoom, true);
            let id = self.next_id;
            self.next_id += 1;
            let adblock = TabAdblock::new(&closed.url);
            self.license_explicit_open(&closed.url, &adblock);
            let (view, ctx, data_dir) = self.make_view(
                window,
                id,
                Kind::Normal,
                &closed.url,
                w,
                h,
                None,
                adblock.clone(),
            );
            if let Some(view) = &view {
                let _ = view.zoom(zoom);
                apply_mute(view, closed.muted);
            }
            self.tabs.insert(at, Tab {
                id,
                kind: Kind::Normal,
                title: closed.title,
                url: closed.url,
                view,
                ctx,
                data_dir,
                created: now_unix(),
                sekali_minutes: self.store.settings.sekali_pakai_minutes.clamp(5, 60),
                last_active: Instant::now(),
                zoom,
                skip_history_once: true,
                pinned: false,
                group,
                muted: closed.muted,
                busy: false,
                loading: false,
                crashed: false,
                scroll_y: 0.0,
                restore_scroll: false,
                favicon: None,
                favicon_origin: None,
                favicon_watermark: 0,
                adblock,
            });
            self.active = at;
            if let Some(g) = &self.tabs[at].group.clone() {
                self.collapsed_groups.retain(|c| c != g);
            }
            self.close_panel();
            self.layout(w, h);
            self.save_session();
        }

        /// Buang satu tab tanpa mengaktifkan tab lain: renderer
        /// dilepas lebih dulu, folder sekali-pakai dihapus sesudah
        /// renderernya mati (Surtur), tab tidur tidak dibangunkan
        /// hanya buat ditutup. Pemanggil yang mengurus tab aktif.
        fn remove_tab_at(&mut self, index: usize) -> bool {
            if index >= self.tabs.len() {
                return false;
            }
            // Tab ter-pin tidak bisa ditutup (Ctrl+W maupun klik
            // × sama-sama lewat sini) sampai pin-nya dilepas.
            if self.tabs[index].pinned {
                return false;
            }
            let tab = self.tabs.remove(index);
            // Tab pemilik persetujuan klik pertama bookmark
            // privat/sekali pakai tertutup: persetujuannya
            // ikut batal, tidak ada yang tersimpan (Hermod).
            if self
                .private_bookmark_pending
                .as_ref()
                .map(|(armed, _)| armed.tab_id)
                == Some(tab.id)
            {
                self.private_bookmark_pending = None;
            }
            // Tutup tab pemilik PiP membersihkan status PiP
            // host; permintaan menu yang masih terbang buat
            // tab itu ikut dibuang biar hasilnya basi.
            if self.pip_tab == Some(tab.id) {
                self.pip_tab = None;
                self.pip_token = 0;
                self.pip_url.clear();
            }
            if self.pip_pending.as_ref().map(|(_, id, _)| *id) == Some(tab.id) {
                self.pip_pending = None;
            }
            self.cert_errors.retain(|(id, _, _)| *id != tab.id);
            // Pertanyaan izin tab tertutup ditolak sekali
            // sebelum webview-nya dibuang.
            self.deny_permission_asks_for_tab(tab.id);
            if self.site_info_tab == Some(tab.id) {
                self.clear_site_info();
                if self.panel == Panel::SiteInfo {
                    self.panel = Panel::None;
                }
            }
            if self.qr_tab == Some(tab.id) {
                self.clear_qr();
                if self.panel == Panel::QrAddress {
                    self.panel = Panel::None;
                }
            }
            if can_reopen_tab(tab.kind.as_str(), &tab.url) {
                self.closed.push(ClosedTab {
                    title: tab.title.clone(),
                    url: tab.url.clone(),
                    zoom: tab.zoom,
                    index,
                    muted: tab.muted,
                    group: tab.group.clone(),
                });
                // Tumpukan dibatasi: yang tertua terbuang.
                if self.closed.len() > MAX_CLOSED_TABS {
                    self.closed.remove(0);
                }
            }
            let sekali_pakai_dir = if tab.kind == Kind::SekaliPakai {
                tab.data_dir.clone()
            } else {
                None
            };
            drop(tab.view);
            drop(tab.ctx);
            if let Some(dir) = sekali_pakai_dir {
                std::thread::spawn(move || {
                    for _ in 0..10 {
                        std::thread::sleep(Duration::from_millis(700));
                        if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
                            break;
                        }
                    }
                });
            }
            true
        }

        fn close_tab(&mut self, window: &tao::window::Window, index: usize, w: f64, h: f64) {
            if !self.remove_tab_at(index) {
                return;
            }
            if self.tabs.is_empty() {
                self.new_tab(window, Kind::Normal, HOME_URL, w, h, true);
                return;
            }
            if self.active >= self.tabs.len() {
                self.active = self.tabs.len() - 1;
            } else if index < self.active {
                self.active -= 1;
            }
            let active = self.active;
            self.activate(window, active, w, h);
            self.save_session();
        }

        /// Tutup tab lain / tab di kanan tab aktif dari menu.
        /// Hanya tab sejenis dengan tab aktif yang ikut, tab
        /// tersemat tidak pernah ikut (Athena/Baldur). Target
        /// dibuang kanan ke kiri tanpa mengaktifkan apa pun di
        /// tengah, jadi tab tidur tidak bangun dan tidak ada
        /// proses baru; tab aktif dipertahankan persis dan
        /// diaktifkan sekali di akhir. Nol target: diam saja.
        fn close_other_tabs(&mut self, window: &tao::window::Window, right_only: bool, w: f64, h: f64) {
            let kinds: Vec<&str> = self.tabs.iter().map(|t| t.kind.as_str()).collect();
            let pinned: Vec<bool> = self.tabs.iter().map(|t| t.pinned).collect();
            let mut targets = close_tab_targets(&kinds, &pinned, self.active, right_only);
            // Anggota grup terlipat tidak tertutup diam-diam
            // (Athena): buka lipatan atau bubarkan grup dulu.
            targets.retain(|i| {
                self.tabs[*i]
                    .group
                    .as_ref()
                    .map(|g| !self.collapsed_groups.contains(g))
                    .unwrap_or(true)
            });
            if targets.is_empty() {
                return;
            }
            let anchor_id = self.tabs[self.active].id;
            for index in targets {
                self.remove_tab_at(index);
            }
            if let Some(pos) = self.tabs.iter().position(|t| t.id == anchor_id) {
                self.active = pos;
            }
            let active = self.active.min(self.tabs.len().saturating_sub(1));
            self.activate(window, active, w, h);
            self.save_session();
        }

        fn sleep_tab(&mut self, index: usize) {
            if index == self.active || index >= self.tabs.len() {
                return;
            }
            // Tab pemilik picture-in-picture tidak pernah
            // ditidurkan selama PiP aktif (idle, 25 detik di
            // latar, batas RAM, maks tab bangun, dan Tidurkan
            // tab lain semuanya lewat sini), biar jendela
            // PiP-nya tidak mati di tengah jalan.
            if self.pip_tab == Some(self.tabs[index].id) {
                return;
            }
            // Tab pemilik job simpan PDF juga tidak
            // ditidurkan selagi job jalan (maks batas
            // waktu job), biar cetaknya tidak mati di
            // tengah jalan; sesudah job selesai aturan
            // tidur biasa berlaku lagi.
            if self
                .pdf_job
                .as_ref()
                .map(|job| job.tab_id == self.tabs[index].id)
                .unwrap_or(false)
            {
                return;
            }
            // Tab pemilik job tangkapan layar juga tidak
            // ditidurkan selagi job jalan (maks batas
            // waktu job), biar tangkapannya tidak mati di
            // tengah jalan.
            if self
                .screenshot_job
                .as_ref()
                .map(|job| job.tab_id == self.tabs[index].id)
                .unwrap_or(false)
            {
                return;
            }
            // Pertanyaan izin tab yang ditidurkan ditolak
            // sekali sebelum webview-nya dibuang.
            let sleep_id = self.tabs[index].id;
            self.deny_permission_asks_for_tab(sleep_id);
            let tab = &mut self.tabs[index];
            if tab.view.is_some() {
                if let Some(view) = &tab.view {
                    if let Ok(url) = view.url() {
                        if !url.is_empty() && !url.starts_with("about:") {
                            tab.url = canonical_url(&url);
                        }
                    }
                }
                tab.view = None;
                tab.restore_scroll = tab.scroll_y > 0.0;
            }
        }

        fn sleep_others(&mut self) {
            for i in 0..self.tabs.len() {
                self.sleep_tab(i);
            }
        }

        fn clear_suggestions(&mut self) {
            self.suggestions.clear();
            self.suggestions_tab = None;
        }

        fn clear_tab_search(&mut self) {
            self.tab_search_query.clear();
            self.tab_search_indices.clear();
            self.tab_search_ids.clear();
            self.tab_search_highlight = None;
        }

        fn clear_bookmark_search(&mut self) {
            self.bookmark_search_query.clear();
            self.bookmark_search_active = false;
            self.bookmark_search_indices.clear();
            self.bookmark_search_keys.clear();
            // Pilihan urutan ikut tertutup; pilihan
            // urutannya sendiri tetap tersimpan per
            // profil dan tidak ikut terhapus. Keluar
            // saringan/panel membatalkan konfirmasi hapus
            // satu bookmark yang dipersenjatai.
            self.bookmark_sort_open = false;
            self.bookmark_delete_confirm = None;
            native::end_bookmark_search();
        }

        fn clear_history_search(&mut self) {
            self.history_search_query.clear();
            self.history_search_active = false;
            self.history_search_indices.clear();
            self.history_search_keys.clear();
            self.history_continue_indices.clear();
            self.history_continue_keys.clear();
            // Keluar saringan/panel membatalkan konfirmasi
            // hapus satu entri dan ekspor riwayat yang
            // sedang dipersenjatai.
            self.history_delete_confirm = None;
            self.history_export_confirm = false;
            native::end_history_search();
        }

        fn clear_reading_search(&mut self) {
            self.reading_search_query.clear();
            self.reading_search_active = false;
            self.reading_status_filter = ReadingStatusFilter::All;
            self.reading_search_indices.clear();
            self.reading_search_keys.clear();
            native::end_reading_search();
        }

        fn clear_reader(&mut self) {
            self.reader_doc = None;
            self.reader_tab = None;
            self.reader_url.clear();
            self.reader_pending = None;
            self.reader_unavailable = false;
            self.reader_reason = ReaderUnavailable::NoArticle;
            self.reader_link_rows.clear();
            self.reader_toc_rows.clear();
            self.reader_toc_open = None;
            self.reader_note_rows.clear();
            self.reader_block_rows.clear();
            self.reader_note_return = None;
            self.reader_fold_rows.clear();
            self.reader_fold_overrides.clear();
        }

        /// Satu pintu ganti panel: meninggalkan panel cari
        /// tab (tutup atau diganti panel lain) selalu
        /// membersihkan kueri dan peta barisnya dari memori;
        /// meninggalkan mode baca membersihkan dokumen,
        /// permintaan pending, dan label tidak tersedianya.
        /// Pemulihan teks bilah alamat ke URL tab aktif
        /// dikerjakan native::sync saat transisi panelnya.
        fn set_panel(&mut self, panel: Panel) {
            // Meninggalkan panel pertanyaan izin tanpa
            // menjawab berarti tolak sekali semua yang
            // menunggu (tutup dialog = tolak sekali).
            if self.panel == Panel::PermissionAsk && panel != Panel::PermissionAsk {
                self.dismiss_permission_asks();
            }
            if self.panel == Panel::Tabs && panel != Panel::Tabs {
                self.clear_tab_search();
                self.clear_bookmark_search();
                self.clear_history_search();
                self.clear_reading_search();
            }
            if self.panel == Panel::Reader && panel != Panel::Reader {
                self.clear_reader();
            }
            if self.panel == Panel::SiteInfo && panel != Panel::SiteInfo {
                self.clear_site_info();
            }
            if self.panel == Panel::QrAddress && panel != Panel::QrAddress {
                self.clear_qr();
            }
            if panel != Panel::Bookmarks && self.bookmark_edit.is_some() {
                // Meninggalkan panel Bookmark membatalkan edit
                // yang belum disimpan; bookmark utuh.
                self.bookmark_edit = None;
                native::clear_bookmark_edit_mode();
            }
            if self.panel != panel
                && (self.panel == Panel::Bookmarks || panel == Panel::Bookmarks)
            {
                // Masuk panel Bookmark mulai tanpa saringan,
                // keluar panel saringan dibersihkan dari
                // memori; tidak pernah dibawa antar panel.
                self.clear_bookmark_search();
            }
            if self.panel != panel
                && (self.panel == Panel::Downloads || panel == Panel::Downloads)
            {
                // Masuk/keluar panel Unduhan membatalkan
                // konfirmasi hapus/batalkan/bersihkan entri
                // yang dipersenjatai.
                self.download_delete_confirm = None;
                self.download_cancel_confirm = None;
                self.download_clear_confirm = None;
                self.download_open_confirm = None;
            }
            if self.panel != panel
                && (self.panel == Panel::History || panel == Panel::History)
            {
                // Masuk panel Riwayat mulai tanpa saringan,
                // keluar panel saringan dibersihkan dari
                // memori; tidak pernah dibawa antar panel.
                self.clear_history_search();
            }
            if self.panel != panel
                && (self.panel == Panel::ReadingList || panel == Panel::ReadingList)
            {
                // Masuk panel Daftar bacaan mulai tanpa
                // saringan kata kunci/status, keluar panel
                // saringan dibersihkan dari memori; tidak
                // pernah dibawa antar panel/profil.
                self.clear_reading_search();
            }
            self.panel = panel;
        }

        /// Keadaan menu mode baca tab aktif buat label
        /// nonaktif beralasan di menu tiga titik: beranda
        /// dan tab tidur tidak pernah dibangunkan/dibuatkan
        /// WebView2 hanya karena menu dibuka.
        fn reader_menu_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => reader_menu_state(&tab.url, tab.view.is_some()),
                None => "invalid",
            }
        }

        /// Buka mode baca dari menu (tanpa shortcut tab
        /// baru): ekstraksi hanya sekarang, dari DOM tab
        /// aktif yang sudah termuat, script di-evaluate ke
        /// webview yang sama (nol renderer/proses baru,
        /// tanpa unduh ulang, halaman tidak diubah). Beranda
        /// native/tab tanpa webview jujur tidak tersedia dan
        /// tidak pernah membuat WebView2. Hasil balik lewat
        /// IPC divalidasi token + id tab + URL saat meminta.
        fn open_reader(&mut self) {
            self.dismiss_permission_asks();
            self.clear_reader();
            self.clear_site_info();
            self.clear_qr();
            self.clear_tab_search();
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.clear_suggestions();
            let Some(tab) = self.tabs.get(self.active) else {
                self.reader_unavailable = true;
                self.panel = Panel::Reader;
                return;
            };
            let (id, url) = (tab.id, tab.url.clone());
            self.reader_tab = Some(id);
            self.reader_url = url.clone();
            self.panel = Panel::Reader;
            native::focus_main(self.hwnd);
            if reader_menu_state(&url, tab.view.is_some()) != "ok" {
                self.reader_unavailable = true;
                return;
            }
            self.reader_seq += 1;
            let token = ipc_random_token(self.reader_seq);
            self.reader_pending = Some((token, id, url));
            let script = reader_extract_script(id, token);
            let ok = self
                .tabs
                .get(self.active)
                .and_then(|t| t.view.as_ref())
                .map(|view| view.evaluate_script(&script).is_ok())
                .unwrap_or(false);
            if !ok {
                self.reader_pending = None;
                self.reader_unavailable = true;
            }
        }

        /// Tutup mode baca dan kembalikan fokus ke halaman
        /// asal (posisi scroll halaman tidak pernah diubah
        /// panel) atau kolom alamat di beranda native.
        fn close_reader(&mut self) {
            self.close_panel();
            match self.tabs.get(self.active) {
                Some(tab) if tab.url != HOME_URL && tab.view.is_some() => {
                    if let Some(view) = &tab.view {
                        let _ = view.focus();
                    }
                }
                _ => native::focus_addr(false),
            }
        }


        /// Klik baris mode baca. Baris judul lipatan
        /// details membuka/menutup isinya di panel yang
        /// sama (keadaan lipatan memori saja per dokumen);
        /// tautan di dalam summary baris tersendiri dan
        /// kliknya mengikuti tautan di bawah, bukan
        /// membuka lipatan. Baris penanda catatan
        /// menggulir panel yang sama ke isi catatannya di
        /// daftar catatan akhir panel dan mengingat blok
        /// penanda yang diklik; klik isi catatan kembali
        /// ke penanda asal persis itu (atau penanda
        /// pertamanya bila belum ada lompatan). Tanpa
        /// navigasi, URL/fragment, riwayat, unduhan, atau
        /// proses/renderer baru. Baris daftar isi hanya
        /// menggulir panel native yang sama ke baris
        /// heading tujuannya (kepala daftar isi membuka/
        /// melipat daftarnya): tanpa navigasi, URL/
        /// fragment, riwayat, atau proses/renderer baru
        /// (Uzume/Eir). Baris tautan keluar mode baca dan
        /// navigasi ke tujuannya di tab yang sama (satu
        /// navigasi nyata, tercatat sekali seperti klik
        /// tautan biasa; tombol Kembali memulihkan halaman
        /// asal). Baris lain, peta basi, atau tab aktif
        /// bukan pemilik dokumen: diam.
        fn click_reader_row(
            &mut self,
            window: &tao::window::Window,
            row: usize,
            w: f64,
            h: f64,
        ) {
            if let Some((_, fold_id)) = self
                .reader_fold_rows
                .iter()
                .find(|(i, _)| *i == row)
                .copied()
            {
                let Some(tab) = self.tabs.get(self.active) else {
                    return;
                };
                if self.reader_tab != Some(tab.id) {
                    return;
                }
                // Balik lipatan dari keadaan tampil
                // sekarang (pilihan user, atau keadaan awal
                // atribut open summary-nya). Baris dibangun
                // ulang sync berikutnya dari dokumen yang
                // sama; tanpa navigasi/unduhan/proses baru.
                let open = self
                    .reader_doc
                    .as_ref()
                    .map(|doc| {
                        reader_open_folds(doc, &self.reader_fold_overrides)
                            .contains(&fold_id)
                    })
                    .unwrap_or(false);
                self.reader_fold_overrides
                    .retain(|(id, _)| *id != fold_id);
                self.reader_fold_overrides.push((fold_id, !open));
                return;
            }
            if let Some((_, target_block, origin)) = self
                .reader_note_rows
                .iter()
                .find(|(i, _, _)| *i == row)
                .copied()
            {
                let Some(tab) = self.tabs.get(self.active) else {
                    return;
                };
                if self.reader_tab != Some(tab.id) {
                    return;
                }
                match origin {
                    // Baris penanda: ingat asal persisnya,
                    // lalu gulir ke isi catatan.
                    Some(ref_block) => {
                        self.reader_note_return =
                            Some((target_block, ref_block));
                        if let Some(Some(target_row)) =
                            self.reader_block_rows.get(target_block)
                        {
                            native::scroll_reader_to_row(
                                self.hwnd,
                                *target_row,
                            );
                        }
                    }
                    // Baris isi catatan: kembali ke penanda
                    // yang diklik bila catatannya sama,
                    // selain itu penanda pertamanya
                    // (target_block).
                    None => {
                        let dest = match self.reader_note_return {
                            Some((note_block, ref_block))
                                if self
                                    .reader_block_rows
                                    .get(note_block)
                                    .is_some_and(|r| *r == Some(row)) =>
                            {
                                ref_block
                            }
                            _ => target_block,
                        };
                        if let Some(Some(target_row)) =
                            self.reader_block_rows.get(dest)
                        {
                            native::scroll_reader_to_row(
                                self.hwnd,
                                *target_row,
                            );
                        }
                    }
                }
                return;
            }
            if let Some((_, target)) =
                self.reader_toc_rows.iter().find(|(i, _)| *i == row)
            {
                let target = *target;
                let Some(tab) = self.tabs.get(self.active) else {
                    return;
                };
                if self.reader_tab != Some(tab.id) {
                    return;
                }
                match target {
                    Some(target_row) => {
                        native::scroll_reader_to_row(self.hwnd, target_row);
                    }
                    None => {
                        // Kepala daftar isi: balik lipatan
                        // dari keadaan tampil sekarang
                        // (pilihan user, atau bawaan jumlah
                        // entri). Baris dibangun ulang sync
                        // berikutnya dari dokumen yang sama.
                        let n = self
                            .reader_doc
                            .as_ref()
                            .map(|doc| {
                                let open = reader_open_folds(
                                    doc,
                                    &self.reader_fold_overrides,
                                );
                                reader_toc_entries_visible(doc, &open).len()
                            })
                            .unwrap_or(0);
                        let open = self
                            .reader_toc_open
                            .unwrap_or(n <= READER_TOC_OPEN_MAX);
                        self.reader_toc_open = Some(!open);
                    }
                }
                return;
            }
            let Some(url) = self
                .reader_link_rows
                .iter()
                .find(|(i, _)| *i == row)
                .map(|(_, u)| u.clone())
            else {
                return;
            };
            let Some(tab) = self.tabs.get(self.active) else {
                return;
            };
            if self.reader_tab != Some(tab.id) || tab.view.is_none() {
                return;
            }
            // navigate_active menutup panel (dokumen mode
            // baca ikut dibersihkan set_panel) lalu memuat
            // tujuan di webview tab yang sama; tidak ada
            // tab/proses/renderer baru.
            self.navigate_active(window, &url, w, h);
        }

        fn clear_site_info(&mut self) {
            self.site_info_tab = None;
            self.site_info_url.clear();
            self.site_info_pending = None;
            self.site_info_state = SiteInfoState::Unavailable;
            self.site_info_cookies.clear();
            self.site_info_total = 0;
            self.site_info_keys.clear();
            self.site_info_confirm_delete = false;
            self.site_info_delete_row = None;
            self.site_info_kind = Kind::Normal;
            self.site_info_perm_rows.clear();
            self.site_info_revoke_all_row = None;
            self.site_info_copy_host_row = None;
            self.site_info_copy_origin_row = None;
            self.site_info_copy_full_address_row = None;
            self.site_info_copy_clean_address_row = None;
            self.site_info_revoked.clear();
            self.site_info_adblock_row = None;
        }

        /// Kode error sertifikat host buat tab+host ini,
        /// bila host pernah melaporkannya.
        fn cert_error_for(&self, id: u64, url: &str) -> Option<i32> {
            let host = host_of(url)?;
            self.cert_errors
                .iter()
                .find(|(tab_id, h, _)| *tab_id == id && *h == host)
                .map(|(_, _, code)| *code)
        }

        /// Keadaan menu Info situs tab aktif buat label
        /// nonaktif beralasan di menu tiga titik: beranda
        /// dan tab tidur tidak pernah dibangunkan/dibuatkan
        /// WebView2 hanya karena menu dibuka. Tab privat
        /// dan Sekali Pakai halaman web tetap "ok".
        fn site_info_menu_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => site_info_menu_state(&tab.url, tab.view.is_some()),
                None => "invalid",
            }
        }

        /// Buka info keamanan situs dari menu (tanpa
        /// shortcut tab baru): panel native overlay, nol
        /// renderer/proses baru, tanpa fetch jaringan.
        /// Status dari URL tab aktif + error sertifikat
        /// host; cookie dari CookieManager host buat URI
        /// aktif (nilai tidak pernah dibaca). Beranda
        /// native/tab tanpa webview/skema non-http(s)
        /// jujur tidak tersedia dan tidak membuat WebView2.
        fn open_site_info(&mut self) {
            self.dismiss_permission_asks();
            self.clear_site_info();
            self.clear_qr();
            self.clear_tab_search();
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.clear_suggestions();
            self.clear_reader();
            let Some(tab) = self.tabs.get(self.active) else {
                self.panel = Panel::SiteInfo;
                return;
            };
            let (id, url, kind) = (tab.id, tab.url.clone(), tab.kind);
            self.site_info_tab = Some(id);
            self.site_info_url = url.clone();
            self.site_info_kind = kind;
            self.panel = Panel::SiteInfo;
            native::focus_main(self.hwnd);
            if url == HOME_URL || tab.view.is_none() || site_origin(&url).is_none() {
                self.site_info_state = SiteInfoState::Unavailable;
                return;
            }
            self.request_site_cookies_now(id, url);
        }

        /// Minta cookie situs ke host buat tab/URL panel;
        /// hasil balik divalidasi token + id tab + URL.
        fn request_site_cookies_now(&mut self, id: u64, url: String) {
            self.site_info_seq += 1;
            let token = self.site_info_seq;
            self.site_info_pending = Some((token, id, url.clone()));
            self.site_info_state = SiteInfoState::Loading;
            let proxy = self.proxy.clone();
            match self.tabs.iter().find(|t| t.id == id).and_then(|t| t.view.as_ref()) {
                Some(view) => request_site_cookies(view, token, id, url, proxy),
                None => {
                    self.site_info_pending = None;
                    self.site_info_state = SiteInfoState::Unavailable;
                }
            }
        }

        /// Klik baris panel Info situs. Baris izin origin
        /// aktif dan baris cabut semua mencabut langsung
        /// tanpa konfirmasi (aksi privasi, berlaku
        /// permintaan berikutnya; sesi kamera/mikrofon
        /// yang sedang jalan berhenti sesudah halaman
        /// dimuat ulang, host tidak bisa menghentikannya
        /// dari sini). Hanya tab normal pemilik panel
        /// yang URL-nya masih sama persis yang boleh
        /// mencabut: tab privat/Sekali Pakai tidak pernah
        /// menyentuh izin profil, baris basi tidak
        /// bertindak. Baris hapus cookie tetap dua klik
        /// (klik pertama meminta konfirmasi menyebut
        /// logout, klik kedua menghapus lewat
        /// CookieManager host lalu memuat ulang daftar).
        /// Baris "Salin host" menyalin host asli hasil
        /// parse saja (logic::copy_host_value, port
        /// nonbawaan ikut), baris "Salin origin"
        /// sesudahnya menyalin skema://host[:port
        /// nonbawaan] saja (logic::copy_origin_value,
        /// host IDN bentuk kanonis punycode), dan baris
        /// "Salin alamat lengkap" sesudahnya menyalin
        /// alamat tab pemilik panel persis apa adanya
        /// termasuk path/query/fragment, hanya userinfo
        /// dibuang (logic::copy_full_address_value;
        /// keterangan barisnya memperingatkan itu sebelum
        /// klik karena query bisa berisi token), dan
        /// baris "Salin alamat bersih" sesudahnya
        /// menyalin alamat yang sama lewat inti
        /// clean_address menu (logic::
        /// copy_clean_address_value: hanya parameter
        /// pelacak/rahasia yang dikenal dan userinfo
        /// dibuang, path dan parameter lain tetap ikut,
        /// keterangan barisnya jujur soal itu sebelum
        /// klik dan toast sesudah menyebut jumlah
        /// dibuang), keempatnya lewat jalur clipboard
        /// in-process yang sama dengan salin alamat,
        /// termasuk tab
        /// privat/sekali pakai atas klik eksplisit ini;
        /// nilai dihitung dari URL panel yang sama
        /// dengan yang tampil, dan baris basi (tab aktif
        /// bukan lagi pemilik panel, tab pemilik sudah
        /// navigasi, atau jenisnya berubah sesudah panel
        /// dibuka) tidak menyalin nilai lama. Toast host/
        /// origin menyebut nilai persis yang tersalin,
        /// toast alamat lengkap/bersih tidak menampilkan
        /// nilainya (bersih menyebut jumlah dibuang),
        /// kegagalan dilaporkan jujur tanpa mengklaim
        /// tersalin.
        /// Nol proses/renderer baru, tanpa shortcut tab
        /// baru. Baris lain tidak navigasi dan tidak
        /// menyalin apa pun.
        fn click_site_info_row(&mut self, row: usize) {
            let copy_clean_address =
                self.site_info_copy_clean_address_row == Some(row);
            let copy_full_address =
                self.site_info_copy_full_address_row == Some(row);
            let copy_origin = self.site_info_copy_origin_row == Some(row);
            if copy_clean_address
                || copy_full_address
                || copy_origin
                || self.site_info_copy_host_row == Some(row)
            {
                let en = self.store.settings.lang == "en";
                let current = self
                    .site_info_tab
                    .and_then(|id| self.tabs.iter().find(|t| t.id == id));
                let Some(tab) = current else { return };
                if self.tabs.get(self.active).map(|t| t.id)
                    != self.site_info_tab
                    || tab.kind != self.site_info_kind
                    || tab.url != self.site_info_url
                {
                    return;
                }
                let mut clean_removed = 0;
                let value = if copy_clean_address {
                    copy_clean_address_value(&self.site_info_url).map(
                        |(value, removed)| {
                            clean_removed = removed;
                            value
                        },
                    )
                } else if copy_full_address {
                    copy_full_address_value(&self.site_info_url)
                } else if copy_origin {
                    copy_origin_value(&self.site_info_url)
                } else {
                    copy_host_value(&self.site_info_url)
                };
                let Some(value) = value else {
                    return;
                };
                let private = self.site_info_kind != Kind::Normal;
                if native::copy_to_clipboard(self.hwnd, &value, private) {
                    let toast = if copy_clean_address {
                        clean_address_toast(clean_removed, en)
                    } else if copy_full_address {
                        copy_full_address_toast(en).to_string()
                    } else if copy_origin {
                        copy_origin_toast(&value, en)
                    } else {
                        copy_host_toast(&value, en)
                    };
                    native::show_toast(self.hwnd, &toast);
                } else {
                    native::show_toast(
                        self.hwnd,
                        if copy_clean_address {
                            copy_clean_address_failure_toast(en)
                        } else if copy_full_address {
                            copy_full_address_failure_toast(en)
                        } else if copy_origin {
                            copy_origin_failure_toast(en)
                        } else {
                            copy_host_failure_toast(en)
                        },
                    );
                }
                return;
            }
            if self.site_info_adblock_row == Some(row) {
                // Toggle pengecualian adblock situs ini:
                // hanya tab normal pemilik panel yang
                // masih aktif dan URL-nya sama persis.
                // Tab privat/Sekali Pakai tidak pernah
                // masuk peta klik ini, jadi daftar profil
                // tidak berubah dari sesi privat. Hasil
                // langsung dicerminkan ke handler webview
                // tab normal; isi yang sudah terblokir di
                // halaman tampil baru ikut dimuat sesudah
                // muat ulang.
                let en = self.store.settings.lang == "en";
                let current = self
                    .site_info_tab
                    .and_then(|id| self.tabs.iter().find(|t| t.id == id));
                let Some(tab) = current else { return };
                if self.tabs.get(self.active).map(|t| t.id)
                    != self.site_info_tab
                    || tab.kind != Kind::Normal
                    || self.site_info_kind != Kind::Normal
                    || tab.url != self.site_info_url
                {
                    return;
                }
                let url = self.site_info_url.clone();
                if let Some(excepted) =
                    self.store.settings.toggle_adblock_exception(&url)
                {
                    self.save_settings();
                    self.sync_adblock_exceptions();
                    let entry = self
                        .store
                        .settings
                        .adblock_exception_entry_for_url(&url)
                        .unwrap_or_default();
                    native::show_toast(
                        self.hwnd,
                        &adblock_toggle_toast(en, excepted, &entry),
                    );
                }
                return;
            }
            let perm_kind = self
                .site_info_perm_rows
                .iter()
                .find(|(r, _)| *r == row)
                .map(|(_, kind)| *kind);
            if perm_kind.is_some() || self.site_info_revoke_all_row == Some(row) {
                let current = self.site_info_tab.and_then(|id| {
                    self.tabs.iter().find(|t| t.id == id)
                });
                let Some(tab) = current else { return };
                if tab.kind != Kind::Normal
                    || self.site_info_kind != Kind::Normal
                    || tab.url != self.site_info_url
                {
                    return;
                }
                let Some(origin) = site_origin(&self.site_info_url) else {
                    return;
                };
                // Jenis sah yang memang tercatat buat
                // origin ini sebelum dicabut: hanya itu
                // yang boleh jadi baris "Tanya dulu"
                // sesudahnya, data rusak tidak mengarang
                // baris.
                let recorded: Vec<SitePermissionKind> = self
                    .store
                    .settings
                    .site_permissions_for_origin(&self.site_info_url)
                    .into_iter()
                    .map(|(kind, _)| kind)
                    .collect();
                let changed = match perm_kind {
                    Some(kind) => {
                        self.store.settings.revoke_site_permission(&origin, kind)
                    }
                    None => {
                        self.store
                            .settings
                            .revoke_site_permissions_for_origin(&origin)
                            > 0
                    }
                };
                if changed {
                    self.save_settings();
                    self.sync_permission_decisions();
                    // Baris yang baru dicabut tetap tampil
                    // di panel yang sama berlabel "Tanya
                    // dulu" (memori panel saja, dibersihkan
                    // saat panel tutup/ganti tab/navigasi/
                    // ganti profil).
                    let just_revoked: Vec<SitePermissionKind> =
                        match perm_kind {
                            Some(kind) => vec![kind],
                            None => recorded,
                        };
                    for kind in just_revoked {
                        if !self.site_info_revoked.contains(&kind) {
                            self.site_info_revoked.push(kind);
                        }
                    }
                }
                return;
            }
            if self.site_info_delete_row != Some(row)
                || self.site_info_state != SiteInfoState::Ready
                || self.site_info_total == 0
            {
                return;
            }
            if !self.site_info_confirm_delete {
                self.site_info_confirm_delete = true;
                return;
            }
            self.site_info_confirm_delete = false;
            let (Some(id), url) = (self.site_info_tab, self.site_info_url.clone()) else {
                return;
            };
            let keys = std::mem::take(&mut self.site_info_keys);
            let deleted = match self
                .tabs
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.view.as_ref())
            {
                Some(view) => delete_site_cookies(view, &url, &keys),
                None => 0,
            };
            if deleted == 0 {
                self.site_info_keys = keys;
                self.site_info_state = SiteInfoState::Unavailable;
                return;
            }
            self.site_info_cookies.clear();
            self.site_info_total = 0;
            self.request_site_cookies_now(id, url);
        }

        /// Cermin pengecualian adblock tersimpan ke
        /// daftar bersama handler webview tab normal
        /// sesudah toggle panel Info situs, supaya
        /// permintaan berikutnya langsung mengikuti
        /// tanpa membaca store dari handler. Handler tab
        /// privat/Sekali Pakai memegang daftar kosong
        /// sendiri dan tidak ikut berubah.
        fn sync_adblock_exceptions(&mut self) {
            *self.adblock_exceptions.borrow_mut() =
                self.store.settings.adblock_exceptions_list();
        }

        /// Cermin keputusan tersimpan ke antrean bersama
        /// sesudah simpan/cabut, supaya handler webview
        /// membaca nilai terbaru tanpa menyentuh store.
        fn sync_permission_decisions(&mut self) {
            self.perm_shared.borrow_mut().decisions =
                self.store.settings.site_permissions_list();
        }

        /// Tolak sekali semua pertanyaan izin yang
        /// menunggu (panel pertanyaan ditutup/diganti,
        /// dialog ditutup = tolak sekali). Tidak ada
        /// yang disimpan.
        fn dismiss_permission_asks(&mut self) {
            let pending: Vec<PendingPermission> =
                std::mem::take(&mut self.perm_shared.borrow_mut().pending);
            for p in pending {
                complete_permission(p, false);
            }
        }

        /// Tolak sekali pertanyaan izin milik satu tab
        /// (tab navigasi, tidur, atau tertutup: halaman
        /// peminta sudah pergi). Panel pertanyaan lanjut
        /// ke antrean berikutnya atau tertutup.
        fn deny_permission_asks_for_tab(&mut self, tab: u64) {
            let mut mine: Vec<PendingPermission> = Vec::new();
            {
                let mut inner = self.perm_shared.borrow_mut();
                let mut i = 0;
                while i < inner.pending.len() {
                    if inner.pending[i].tab == tab {
                        mine.push(inner.pending.remove(i));
                    } else {
                        i += 1;
                    }
                }
            }
            for p in mine {
                complete_permission(p, false);
            }
            if self.panel == Panel::PermissionAsk
                && self.perm_shared.borrow().pending.is_empty()
            {
                self.panel = Panel::None;
            }
        }

        /// Buka panel Izin situs dari menu (tanpa
        /// shortcut tab baru): daftar keputusan
        /// tersimpan profil aktif saja, dari beranda
        /// native pun tampil tanpa membuat WebView2.
        fn open_site_permissions(&mut self) {
            self.dismiss_permission_asks();
            self.clear_tab_search();
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.clear_suggestions();
            self.clear_reader();
            self.clear_site_info();
            self.clear_qr();
            self.panel = Panel::Permissions;
            native::focus_main(self.hwnd);
        }

        /// Klik baris panel Izin situs: baris keputusan
        /// mencabut keputusan itu (berlaku permintaan
        /// berikutnya; sesi kamera/mikrofon yang sedang
        /// jalan tidak bisa dihentikan host dari sini,
        /// berhenti sesudah halaman dimuat ulang).
        /// Baris info tidak bertindak.
        fn click_permission_row(&mut self, row: usize) {
            let Some(Some((origin, kind))) = self.perm_list_keys.get(row).cloned()
            else {
                return;
            };
            if self.store.settings.revoke_site_permission(&origin, kind) {
                self.save_settings();
                self.sync_permission_decisions();
            }
        }

        /// Klik baris panel pertanyaan izin. Urutan
        /// baris: 0 info peminta, 1 izinkan sekali,
        /// 2 selalu izinkan (tab normal saja), terakhir
        /// tolak (tab normal: selalu ditolak tersimpan;
        /// tab privat/Sekali Pakai: tolak sekali, tidak
        /// disimpan). Permintaan dobel tab+origin+jenis
        /// yang sama ikut dijawab pilihan yang sama.
        /// Antrean berikutnya langsung ditanyakan;
        /// habis berarti panel tertutup.
        fn click_permission_ask_row(&mut self, row: usize) {
            let Some(head) = self.perm_shared.borrow().pending.first().map(|p| {
                (p.tab, p.origin.clone(), p.kind, p.normal)
            }) else {
                self.panel = Panel::None;
                return;
            };
            let (tab, origin, kind, normal) = head;
            let deny_row = if normal { 3 } else { 2 };
            let (allow, always) = match row {
                1 => (true, false),
                2 if normal => (true, true),
                r if r == deny_row => (false, normal),
                _ => return,
            };
            let mut answered: Vec<PendingPermission> = Vec::new();
            {
                let mut inner = self.perm_shared.borrow_mut();
                let mut i = 0;
                while i < inner.pending.len() {
                    let p = &inner.pending[i];
                    if p.tab == tab && p.origin == origin && p.kind == kind {
                        answered.push(inner.pending.remove(i));
                    } else {
                        i += 1;
                    }
                }
            }
            if always
                && self
                    .store
                    .settings
                    .set_site_permission(&origin, kind, allow)
            {
                self.save_settings();
                self.sync_permission_decisions();
            }
            for p in answered {
                complete_permission(p, allow);
            }
            if self.perm_shared.borrow().pending.is_empty() {
                self.panel = Panel::None;
                if self
                    .tabs
                    .get(self.active)
                    .map(|t| t.url == HOME_URL)
                    .unwrap_or(false)
                {
                    native::focus_addr(false);
                }
            }
        }

        /// Keadaan menu tambah daftar bacaan buat tab
        /// aktif: hanya tab normal berisi halaman
        /// http/https committed sah tanpa kredensial yang
        /// "ok". Tab privat/sekali pakai tidak pernah
        /// masuk daftar persisten, beranda native ditolak,
        /// skema lain/URL berkredensial tidak bisa disimpan.
        fn reading_add_state(&self) -> &'static str {
            let Some(tab) = self.tabs.get(self.active) else {
                return "invalid";
            };
            match tab.kind {
                Kind::Private => "private",
                Kind::SekaliPakai => "sekali",
                Kind::Normal if tab.url == HOME_URL => "home",
                Kind::Normal if reading_list_url_ok(&tab.url) => "ok",
                Kind::Normal => "invalid",
            }
        }

        /// Tambah tab aktif ke daftar bacaan dari menu
        /// (tanpa shortcut): judul + URL committed saja,
        /// tanpa isi halaman/snapshot/favicon, nol proses
        /// atau renderer baru, tab tidur tidak dibangunkan.
        /// Hasilnya toast jujur: ditambah, diperbarui
        /// (URL sama), penuh semua belum dibaca, atau
        /// halaman tidak bisa disimpan.
        fn add_reading_active(&mut self) {
            let en = self.store.settings.lang == "en";
            if self.reading_add_state() != "ok" {
                native::show_toast(
                    self.hwnd,
                    if en {
                        "This page cannot be saved"
                    } else {
                        "Halaman ini tidak bisa disimpan"
                    },
                );
                return;
            }
            let Some(tab) = self.tabs.get(self.active) else {
                return;
            };
            let (title, url) = (tab.title.clone(), tab.url.clone());
            let label = match self.store.add_reading(&title, &url, now_unix()) {
                AddReading::Added => {
                    if en { "Added to reading list" } else { "Ditambahkan ke daftar bacaan" }
                }
                AddReading::Updated => {
                    if en { "Reading list updated" } else { "Daftar bacaan diperbarui" }
                }
                AddReading::FullUnread => {
                    if en {
                        "Reading list full: mark some as read"
                    } else {
                        "Daftar bacaan penuh: tandai sebagian sudah dibaca"
                    }
                }
                AddReading::Rejected => {
                    if en {
                        "This page cannot be saved"
                    } else {
                        "Halaman ini tidak bisa disimpan"
                    }
                }
            };
            native::show_toast(self.hwnd, label);
        }

        /// Buka panel daftar bacaan dari menu (tanpa
        /// shortcut): daftar persisten profil aktif saja,
        /// dari beranda native pun tampil tanpa membuat
        /// WebView2.
        fn open_reading_list(&mut self) {
            self.dismiss_permission_asks();
            self.clear_tab_search();
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.clear_suggestions();
            self.clear_reader();
            self.clear_site_info();
            self.clear_qr();
            self.panel = Panel::ReadingList;
            native::focus_main(self.hwnd);
        }

        /// Apakah saringan daftar bacaan sedang aktif:
        /// kata kunci bukan kosong/spasi saja atau status
        /// bukan Semua.
        fn reading_filter_active(&self) -> bool {
            !self.reading_search_query.trim().is_empty()
                || self.reading_status_filter != ReadingStatusFilter::All
        }

        /// Klik baris panel daftar bacaan: baris 0 "Cari
        /// daftar bacaan" mengubah kolom alamat jadi
        /// kolom cari (ketikan menyaring langsung, Enter
        /// selesai, Esc keluar saringan), tiga baris
        /// berikutnya pilihan status Semua/Belum dibaca/
        /// Sudah dibaca di bawahnya (masukan Baldur),
        /// baris "Hapus saringan" selama saringan aktif,
        /// lalu tiga baris per hasil (judul membuka di
        /// tab aktif, tandai sudah/belum dibaca manual,
        /// hapus entri). Tanpa shortcut baru, nol
        /// proses/renderer/fetch baru: saringan hanya
        /// daftar bacaan profil aktif di memori, dan tab
        /// privat/sekali pakai memang tidak pernah masuk
        /// daftar itu. Baris hasil dipetakan ke indeks
        /// entri asli render terakhir dan empatan
        /// judul/alamat/waktu/statusnya dicek, jadi
        /// membuka, menandai, atau menghapus hasil
        /// tersaring selalu mengenai entri yang terlihat
        /// itu walau daftar bergeser (masukan Khonsu);
        /// target hilang/berubah tidak melakukan apa-apa
        /// selain daftar disegarkan render berikutnya,
        /// gagal simpan jujur gagal. Membuka tidak pernah
        /// mengubah status dibaca dan alamat divalidasi
        /// ulang sebelum navigasi. Klik pilihan status,
        /// tandai, dan hapus selama kolom cari memegang
        /// kolom alamat mengembalikan fokus ke kolom itu
        /// tanpa mengubah kata kuncinya (masukan Hathor);
        /// sesudah Enter selesai mengetik klik panel
        /// tidak merebut fokus kembali.
        fn click_reading_row(
            &mut self,
            window: &tao::window::Window,
            row: usize,
            w: f64,
            h: f64,
        ) {
            let en = self.store.settings.lang == "en";
            let Some(kind) = reading_panel_row(
                row,
                self.reading_search_indices.len(),
                self.reading_filter_active(),
            ) else {
                return;
            };
            match kind {
                ReadingPanelRow::Search => {
                    self.clear_suggestions();
                    self.reading_search_active = true;
                    let query = self.reading_search_query.clone();
                    native::begin_reading_search(&query);
                }
                ReadingPanelRow::StatusOption(status) => {
                    self.clear_suggestions();
                    self.reading_status_filter = status;
                    if self.reading_search_active {
                        native::focus_reading_search();
                    }
                }
                ReadingPanelRow::ClearFilter => {
                    // Kembali daftar penuh tanpa navigasi
                    // dan tanpa mengubah daftar bacaan
                    // apa pun; kata kunci dan status
                    // dibersihkan dari memori panel.
                    self.clear_reading_search();
                }
                ReadingPanelRow::Empty => {
                    if self.reading_search_active {
                        native::focus_reading_search();
                    }
                }
                ReadingPanelRow::Open(pos)
                | ReadingPanelRow::Mark(pos)
                | ReadingPanelRow::Remove(pos) => {
                    let (Some(&index), Some((title, url, added_unix, read))) = (
                        self.reading_search_indices.get(pos),
                        self.reading_search_keys.get(pos).cloned(),
                    ) else {
                        return;
                    };
                    let refs: Vec<(&str, &str, u64, bool)> = self
                        .store
                        .reading_list
                        .iter()
                        .map(|e| {
                            (e.title.as_str(), e.url.as_str(), e.added_unix, e.read)
                        })
                        .collect();
                    let Some(index) = resolve_reading_index(
                        &refs, index, &title, &url, added_unix, read,
                    ) else {
                        if self.reading_search_active {
                            native::focus_reading_search();
                        }
                        return;
                    };
                    let entry = self.store.reading_list[index].clone();
                    match kind {
                        ReadingPanelRow::Open(_) => {
                            if reading_list_url_ok(&entry.url) {
                                // Skema huruf besar (edit tangan)
                                // tetap dibuka sebagai alamat,
                                // bukan pencarian: normalisasi
                                // kolom alamat hanya mengenal
                                // http:// dan https:// huruf
                                // kecil. Navigasi menutup panel
                                // dan membersihkan saringan.
                                let url = match entry.url.split_once("://") {
                                    Some((scheme, rest)) => format!(
                                        "{}://{rest}",
                                        scheme.to_ascii_lowercase()
                                    ),
                                    None => entry.url.clone(),
                                };
                                self.navigate_active(window, &url, w, h);
                            } else {
                                native::show_toast(
                                    self.hwnd,
                                    if en {
                                        "This link cannot be opened"
                                    } else {
                                        "Tautan ini tidak bisa dibuka"
                                    },
                                );
                                if self.reading_search_active {
                                    native::focus_reading_search();
                                }
                            }
                        }
                        ReadingPanelRow::Mark(_) => {
                            let ok = self.store.set_reading_read_exact(
                                index,
                                &title,
                                &url,
                                added_unix,
                                read,
                                !read,
                            );
                            if !ok {
                                native::show_toast(
                                    self.hwnd,
                                    if en {
                                        "Failed to update reading list."
                                    } else {
                                        "Gagal memperbarui daftar bacaan."
                                    },
                                );
                            }
                            if self.reading_search_active {
                                native::focus_reading_search();
                            }
                        }
                        _ => {
                            let ok = self.store.remove_reading_exact(
                                index,
                                &title,
                                &url,
                                added_unix,
                                read,
                            );
                            if !ok {
                                native::show_toast(
                                    self.hwnd,
                                    if en {
                                        "Failed to remove from reading list."
                                    } else {
                                        "Gagal menghapus dari daftar bacaan."
                                    },
                                );
                            }
                            if self.reading_search_active {
                                native::focus_reading_search();
                            }
                        }
                    }
                }
            }
        }

        /// Keadaan item menu PiP tab aktif buat label
        /// masuk/keluar dan nonaktif beralasan di menu tiga
        /// titik (sesudah Mode baca): dari data host saja,
        /// tanpa evaluate script hanya buat membuka menu.
        fn pip_menu_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => pip_menu_state(
                    &tab.url,
                    tab.view.is_some(),
                    self.pip_tab == Some(tab.id),
                ),
                None => "invalid",
            }
        }

        /// Picture-in-picture video dari menu (tanpa shortcut
        /// tab baru): script tetap di-evaluate ke webview tab
        /// aktif yang sudah ada, nol renderer/proses baru,
        /// tanpa unduh ulang, tanpa menyalin src. Sudah PiP
        /// di tab ini berarti toggle keluar (diurus script);
        /// PiP di tab lain dikeluarkan dulu dari tab lamanya
        /// (satu PiP aktif, niat terakhir yang menang).
        /// Beranda native/tab tanpa webview jujur tidak
        /// tersedia lewat toast dan tidak pernah membuat
        /// WebView2. Hasil balik lewat IPC hanya enum status
        /// pendek, divalidasi token + id tab + URL saat
        /// meminta; kegagalan dilabeli toast dua bahasa.
        /// Tab privat dan Sekali Pakai boleh selama tabnya
        /// hidup, tidak ada jejak PiP yang disimpan ke disk.
        fn toggle_pip(&mut self, w: f64, h: f64) {
            self.close_panel();
            self.clear_tab_search();
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.clear_suggestions();
            // Panel tertutup dan halaman tampil lagi sebelum
            // script jalan, biar video yang dipilih memang
            // yang terlihat user.
            self.layout(w, h);
            let lang_en = self.store.settings.lang == "en";
            let toast_tidak_tersedia = |app: &App| {
                if let Some(label) = pip_label(PipStatus::TidakTersedia, lang_en) {
                    native::show_toast(app.hwnd, label);
                }
            };
            let Some(tab) = self.tabs.get(self.active) else {
                toast_tidak_tersedia(self);
                return;
            };
            if tab.url == HOME_URL || tab.view.is_none() {
                toast_tidak_tersedia(self);
                return;
            }
            let (id, url) = (tab.id, tab.url.clone());
            // Satu PiP aktif: pemilik lama di tab lain
            // dikeluarkan dari webview-nya yang sudah hidup
            // sebelum permintaan baru jalan. Pemilik PiP
            // tidak pernah ditidurkan, jadi view-nya ada;
            // kalau sudah tidak ada, statusnya dibersihkan
            // jalur tutup/navigasi yang sudah ada.
            if let Some(old_id) = self.pip_tab {
                if old_id != id {
                    let exit = pip_exit_script(old_id, self.pip_token);
                    if let Some(view) = self
                        .tabs
                        .iter()
                        .find(|t| t.id == old_id)
                        .and_then(|t| t.view.as_ref())
                    {
                        let _ = view.evaluate_script(&exit);
                    }
                }
            }
            self.pip_seq += 1;
            let token = ipc_random_token(self.pip_seq);
            self.pip_pending = Some((token, id, url));
            let script = pip_script(id, token);
            let ok = self
                .tabs
                .get(self.active)
                .and_then(|t| t.view.as_ref())
                .map(|view| view.evaluate_script(&script).is_ok())
                .unwrap_or(false);
            if !ok {
                self.pip_pending = None;
                toast_tidak_tersedia(self);
            }
        }

        /// Keadaan menu simpan PDF buat tab aktif (logic
        /// murni): beranda native dan tab tidur nonaktif
        /// berlabel, job lain jalan menahan klik kedua.
        fn pdf_save_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => {
                    pdf_save_state(&tab.url, tab.view.is_some(), self.pdf_job.is_some())
                }
                None => "invalid",
            }
        }

        /// Konfirmasi native OK/Batal (MessageBox sistem;
        /// teks tombol mengikuti bahasa Windows). True
        /// hanya bila user memilih OK/Lanjut.
        fn confirm_native(&self, text: &str, title: &str) -> bool {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                MessageBoxW, IDOK, MB_ICONWARNING, MB_OKCANCEL,
            };
            let text_w: Vec<u16> = std::ffi::OsStr::new(text)
                .encode_wide()
                .chain([0])
                .collect();
            let title_w: Vec<u16> = std::ffi::OsStr::new(title)
                .encode_wide()
                .chain([0])
                .collect();
            unsafe {
                MessageBoxW(
                    self.hwnd as _,
                    text_w.as_ptr(),
                    title_w.as_ptr(),
                    MB_OKCANCEL | MB_ICONWARNING,
                ) == IDOK
            }
        }

        /// Simpan halaman tab aktif sebagai PDF dari menu
        /// (tanpa shortcut): PrintToPdf host pada webview
        /// yang sudah hidup, nol renderer/proses baru,
        /// tanpa unduh ulang, header/footer dan background
        /// graphics dimatikan. Dialog simpan native pola
        /// ekspor bookmark, folder awal Downloads, nama
        /// awal dari judul disanitasi (tanpa URL/query/
        /// userinfo), ekstensi .pdf dipaksa dan timpa
        /// selalu diperingatkan. Tab privat/Sekali Pakai
        /// diperingatkan dulu berkasnya menetap di luar
        /// mode privat. Batal di titik mana pun tidak
        /// membuat berkas. Hasil dicetak ke berkas
        /// sementara lalu dipindah atomik; label tersimpan
        /// hanya sesudah berkas final ada dan ukurannya
        /// di atas nol. Satu job pada satu waktu.
        fn save_pdf_active(&mut self) {
            use std::os::windows::ffi::OsStrExt;
            let en = self.store.settings.lang == "en";
            match self.pdf_save_state_active() {
                "ok" => {}
                "busy" => {
                    native::show_toast(self.hwnd, &pdf_status_label(en, "busy", ""));
                    return;
                }
                _ => {
                    native::show_toast(
                        self.hwnd,
                        &pdf_status_label(en, "unavailable", ""),
                    );
                    return;
                }
            }
            let Some(tab) = self.tabs.get(self.active) else {
                return;
            };
            let (tab_id, kind, title, url) =
                (tab.id, tab.kind, tab.title.clone(), tab.url.clone());
            if kind != Kind::Normal {
                let text = if en {
                    "Private mode: the PDF file will stay on this device after the session ends."
                } else {
                    "Mode privat: berkas PDF akan tetap tersimpan di perangkat setelah sesi berakhir."
                };
                if !self.confirm_native(text, "Hampa") {
                    native::show_toast(
                        self.hwnd,
                        &pdf_status_label(en, "cancelled", ""),
                    );
                    return;
                }
            }
            // Dialog simpan native, pola ekspor bookmark.
            let chosen = {
                use windows_sys::Win32::UI::Controls::Dialogs::{
                    GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
                    OFN_PATHMUSTEXIST, OPENFILENAMEW,
                };
                let mut file = [0u16; 1024];
                for (i, c) in pdf_file_name(&title, &url).encode_utf16().enumerate() {
                    if i < file.len() - 1 {
                        file[i] = c;
                    }
                }
                let filter: Vec<u16> = "PDF\0*.pdf\0\0".encode_utf16().collect();
                let def_ext: Vec<u16> = "pdf\0".encode_utf16().collect();
                let title_w: Vec<u16> = std::ffi::OsStr::new(if en {
                    "Save page as PDF"
                } else {
                    "Simpan halaman sebagai PDF"
                })
                .encode_wide()
                .chain([0])
                .collect();
                let dl = downloads_dir();
                let initial_dir: Vec<u16> = if dl.is_dir() {
                    dl.as_os_str().encode_wide().chain([0]).collect()
                } else {
                    Vec::new()
                };
                unsafe {
                    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                    ofn.hwndOwner = self.hwnd as _;
                    ofn.lpstrFilter = filter.as_ptr();
                    ofn.lpstrFile = file.as_mut_ptr();
                    ofn.nMaxFile = file.len() as u32;
                    ofn.lpstrTitle = title_w.as_ptr();
                    ofn.lpstrDefExt = def_ext.as_ptr();
                    if !initial_dir.is_empty() {
                        ofn.lpstrInitialDir = initial_dir.as_ptr();
                    }
                    ofn.Flags =
                        OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;
                    if GetSaveFileNameW(&mut ofn) == 0 {
                        None
                    } else {
                        let end =
                            file.iter().position(|c| *c == 0).unwrap_or(file.len());
                        Some(String::from_utf16_lossy(&file[..end]))
                    }
                }
            };
            let Some(chosen) = chosen else {
                native::show_toast(self.hwnd, &pdf_status_label(en, "cancelled", ""));
                return;
            };
            // Ekstensi .pdf dipaksa; kalau pemaksaan itu
            // menunjuk berkas lain yang sudah ada, timpa
            // diperingatkan dulu (dialog hanya memperingatkan
            // nama persis yang diketik user).
            let forced = pdf_force_extension(&chosen);
            if forced != chosen && std::path::Path::new(&forced).exists() {
                let name = std::path::Path::new(&forced)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| forced.clone());
                let text = if en {
                    format!("{name} already exists. Replace it?")
                } else {
                    format!("Berkas {name} sudah ada. Timpa?")
                };
                if !self.confirm_native(&text, "Hampa") {
                    native::show_toast(
                        self.hwnd,
                        &pdf_status_label(en, "cancelled", ""),
                    );
                    return;
                }
            }
            // Tab bisa saja berubah selagi dialog terbuka
            // (dialog modal, tapi jujur tetap dicek): job
            // hanya jalan buat tab yang sama persis.
            let still = self
                .tabs
                .get(self.active)
                .map(|t| t.id == tab_id && t.url == url && t.view.is_some())
                .unwrap_or(false);
            if !still || self.pdf_job.is_some() {
                native::show_toast(
                    self.hwnd,
                    &pdf_status_label(
                        en,
                        if self.pdf_job.is_some() { "busy" } else { "tab_gone" },
                        "",
                    ),
                );
                return;
            }
            self.pdf_seq += 1;
            let token = self.pdf_seq;
            let target = PathBuf::from(&forced);
            let temp = target.with_file_name(format!(".hampa-pdf-{token}.tmp"));
            let _ = std::fs::remove_file(&temp);
            self.pdf_job = Some(PdfJob {
                token,
                tab_id,
                url: url.clone(),
                target,
                temp: temp.clone(),
                started: Instant::now(),
            });
            let proxy = self.proxy.clone();
            let temp_event = temp.to_string_lossy().into_owned();
            let started = self
                .tabs
                .get(self.active)
                .and_then(|t| t.view.as_ref())
                .map(|view| print_view_to_pdf(view, &temp, move |ok| {
                    let _ = proxy.send_event(UserEvent::PdfDone(token, ok, temp_event));
                }))
                .unwrap_or(false);
            if !started {
                self.pdf_job = None;
                let _ = std::fs::remove_file(&temp);
                native::show_toast(
                    self.hwnd,
                    &pdf_status_label(
                        en,
                        "failed",
                        if en {
                            "The page could not be printed."
                        } else {
                            "Halaman tidak bisa dicetak."
                        },
                    ),
                );
            }
        }

        /// Hasil PrintToPdf host. Token basi (job sudah
        /// dibatalkan) hanya membuang berkas sementaranya
        /// tanpa label. Gagal membuang berkas sementara
        /// dan berlabel alasan. Sukses dipindah atomik ke
        /// target, lalu label tersimpan hanya sesudah
        /// berkas final ada dan ukurannya di atas nol.
        fn finish_pdf(&mut self, token: u64, ok: bool, temp: &str) {
            let en = self.store.settings.lang == "en";
            let current = self
                .pdf_job
                .as_ref()
                .map(|job| job.token == token)
                .unwrap_or(false);
            if !current {
                let _ = std::fs::remove_file(temp);
                return;
            }
            let job = self.pdf_job.take().expect("job pdf");
            let fail = |app: &App, reason: &str| {
                let _ = std::fs::remove_file(&job.temp);
                native::show_toast(app.hwnd, &pdf_status_label(en, "failed", reason));
            };
            if !ok {
                fail(
                    self,
                    if en {
                        "The page could not be printed."
                    } else {
                        "Halaman tidak bisa dicetak."
                    },
                );
                return;
            }
            let size = std::fs::metadata(&job.temp).map(|m| m.len()).unwrap_or(0);
            if size == 0 {
                fail(
                    self,
                    if en {
                        "The resulting file was empty."
                    } else {
                        "Berkas hasil kosong."
                    },
                );
                return;
            }
            // Pindah atomik dalam folder yang sama; di
            // Windows rename menggantikan target yang
            // sudah diperingatkan dialog/konfirmasi.
            if std::fs::rename(&job.temp, &job.target).is_err() {
                fail(
                    self,
                    if en {
                        "The file could not be written to that folder."
                    } else {
                        "Berkas tidak bisa ditulis ke folder itu."
                    },
                );
                return;
            }
            let final_size =
                std::fs::metadata(&job.target).map(|m| m.len()).unwrap_or(0);
            if final_size == 0 {
                let _ = std::fs::remove_file(&job.target);
                native::show_toast(
                    self.hwnd,
                    &pdf_status_label(
                        en,
                        "failed",
                        if en {
                            "The resulting file was empty."
                        } else {
                            "Berkas hasil kosong."
                        },
                    ),
                );
                return;
            }
            let name = job
                .target
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            native::show_toast(self.hwnd, &pdf_status_label(en, "saved", &name));
        }

        /// Jaga job PDF tiap tick sync: tab ditutup atau
        /// navigasi ke URL lain sebelum selesai membatalkan
        /// job (berkas sementara dibuang, hasil yang datang
        /// sesudahnya basi), lewat batas waktu juga gagal
        /// jujur. Pindah tab saja tidak membatalkan.
        fn check_pdf_job(&mut self) {
            let Some(job) = &self.pdf_job else {
                return;
            };
            let tab_ok = self
                .tabs
                .iter()
                .any(|t| t.id == job.tab_id && t.url == job.url && t.view.is_some());
            let timed_out =
                job.started.elapsed() > Duration::from_secs(PDF_TIMEOUT_SECS);
            if tab_ok && !timed_out {
                return;
            }
            let job = self.pdf_job.take().expect("job pdf");
            let _ = std::fs::remove_file(&job.temp);
            let en = self.store.settings.lang == "en";
            native::show_toast(
                self.hwnd,
                &pdf_status_label(en, if timed_out { "timeout" } else { "tab_gone" }, ""),
            );
        }

        /// Keadaan menu tangkapan layar buat tab aktif
        /// (logic murni): beranda native dan tab tidur
        /// nonaktif berlabel, tangkapan lain jalan menahan
        /// klik kedua.
        fn screenshot_save_state_active(&self) -> &'static str {
            match self.tabs.get(self.active) {
                Some(tab) => screenshot_save_state(
                    &tab.url,
                    tab.view.is_some(),
                    self.screenshot_job.is_some(),
                ),
                None => "invalid",
            }
        }

        /// Simpan tangkapan layar halaman terlihat tab
        /// aktif sebagai PNG dari menu (tanpa shortcut):
        /// CapturePreview host pada webview yang sudah
        /// hidup, hanya viewport terlihat (bukan halaman
        /// penuh), nol renderer/proses/fetch baru, tanpa
        /// unduh ulang. Dialog simpan native pola simpan
        /// PDF, folder awal Downloads, nama usulan
        /// hampa-<host>-YYYYMMDD-HHmmss.png waktu lokal
        /// (tab privat/Sekali Pakai hampa-privat-... tanpa
        /// host), ekstensi .png dipaksa dan timpa selalu
        /// diperingatkan. Tab privat/Sekali Pakai hanya
        /// menyimpan atas perintah eksplisit ini sesudah
        /// diperingatkan berkasnya menetap di luar mode
        /// privat; tidak dicatat riwayat/unduhan/sesi/log/
        /// store. Batal di titik mana pun tidak membuat
        /// berkas. Hasil ditulis ke berkas sementara lalu
        /// dipindah atomik; label tersimpan hanya sesudah
        /// berkas final ada dan ukurannya di atas nol.
        /// Satu tangkapan pada satu waktu.
        fn save_screenshot_active(&mut self) {
            use std::os::windows::ffi::OsStrExt;
            let en = self.store.settings.lang == "en";
            match self.screenshot_save_state_active() {
                "ok" => {}
                "busy" => {
                    native::show_toast(
                        self.hwnd,
                        &screenshot_status_label(en, "busy", ""),
                    );
                    return;
                }
                _ => {
                    native::show_toast(
                        self.hwnd,
                        &screenshot_status_label(en, "unavailable", ""),
                    );
                    return;
                }
            }
            let Some(tab) = self.tabs.get(self.active) else {
                return;
            };
            let (tab_id, kind, url) = (tab.id, tab.kind, tab.url.clone());
            if kind != Kind::Normal {
                let text = if en {
                    "Private mode: the screenshot file will stay on this device after the session ends."
                } else {
                    "Mode privat: berkas tangkapan layar akan tetap tersimpan di perangkat setelah sesi berakhir."
                };
                if !self.confirm_native(text, "Hampa") {
                    native::show_toast(
                        self.hwnd,
                        &screenshot_status_label(en, "cancelled", ""),
                    );
                    return;
                }
            }
            // Dialog simpan native, pola simpan PDF.
            let chosen = {
                use windows_sys::Win32::System::SystemInformation::GetLocalTime;
                use windows_sys::Win32::UI::Controls::Dialogs::{
                    GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
                    OFN_PATHMUSTEXIST, OPENFILENAMEW,
                };
                let mut now: windows_sys::Win32::Foundation::SYSTEMTIME =
                    unsafe { std::mem::zeroed() };
                unsafe { GetLocalTime(&mut now) };
                let default_name = screenshot_file_name(
                    &url,
                    kind != Kind::Normal,
                    now.wYear as u32,
                    now.wMonth as u32,
                    now.wDay as u32,
                    now.wHour as u32,
                    now.wMinute as u32,
                    now.wSecond as u32,
                );
                let mut file = [0u16; 1024];
                for (i, c) in default_name.encode_utf16().enumerate() {
                    if i < file.len() - 1 {
                        file[i] = c;
                    }
                }
                let filter: Vec<u16> = "PNG\0*.png\0\0".encode_utf16().collect();
                let def_ext: Vec<u16> = "png\0".encode_utf16().collect();
                let title_w: Vec<u16> = std::ffi::OsStr::new(if en {
                    "Save screenshot of visible page (PNG)"
                } else {
                    "Simpan tangkapan layar halaman terlihat (PNG)"
                })
                .encode_wide()
                .chain([0])
                .collect();
                let dl = downloads_dir();
                let initial_dir: Vec<u16> = if dl.is_dir() {
                    dl.as_os_str().encode_wide().chain([0]).collect()
                } else {
                    Vec::new()
                };
                unsafe {
                    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                    ofn.hwndOwner = self.hwnd as _;
                    ofn.lpstrFilter = filter.as_ptr();
                    ofn.lpstrFile = file.as_mut_ptr();
                    ofn.nMaxFile = file.len() as u32;
                    ofn.lpstrTitle = title_w.as_ptr();
                    ofn.lpstrDefExt = def_ext.as_ptr();
                    if !initial_dir.is_empty() {
                        ofn.lpstrInitialDir = initial_dir.as_ptr();
                    }
                    ofn.Flags =
                        OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;
                    if GetSaveFileNameW(&mut ofn) == 0 {
                        None
                    } else {
                        let end =
                            file.iter().position(|c| *c == 0).unwrap_or(file.len());
                        Some(String::from_utf16_lossy(&file[..end]))
                    }
                }
            };
            let Some(chosen) = chosen else {
                native::show_toast(
                    self.hwnd,
                    &screenshot_status_label(en, "cancelled", ""),
                );
                return;
            };
            // Ekstensi .png dipaksa; kalau pemaksaan itu
            // menunjuk berkas lain yang sudah ada, timpa
            // diperingatkan dulu (dialog hanya memperingatkan
            // nama persis yang diketik user).
            let forced = screenshot_force_extension(&chosen);
            if forced != chosen && std::path::Path::new(&forced).exists() {
                let name = std::path::Path::new(&forced)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| forced.clone());
                let text = if en {
                    format!("{name} already exists. Replace it?")
                } else {
                    format!("Berkas {name} sudah ada. Timpa?")
                };
                if !self.confirm_native(&text, "Hampa") {
                    native::show_toast(
                        self.hwnd,
                        &screenshot_status_label(en, "cancelled", ""),
                    );
                    return;
                }
            }
            // Tab bisa saja berubah selagi dialog terbuka
            // (dialog modal, tapi jujur tetap dicek): job
            // hanya jalan buat tab yang sama persis.
            let still = self
                .tabs
                .get(self.active)
                .map(|t| t.id == tab_id && t.url == url && t.view.is_some())
                .unwrap_or(false);
            if !still || self.screenshot_job.is_some() {
                native::show_toast(
                    self.hwnd,
                    &screenshot_status_label(
                        en,
                        if self.screenshot_job.is_some() {
                            "busy"
                        } else {
                            "tab_gone"
                        },
                        "",
                    ),
                );
                return;
            }
            self.screenshot_seq += 1;
            let token = self.screenshot_seq;
            let target = PathBuf::from(&forced);
            let temp = target.with_file_name(format!(".hampa-screenshot-{token}.tmp"));
            let _ = std::fs::remove_file(&temp);
            self.screenshot_job = Some(ScreenshotJob {
                token,
                tab_id,
                url: url.clone(),
                target,
                temp: temp.clone(),
                started: Instant::now(),
            });
            let proxy = self.proxy.clone();
            let temp_event = temp.to_string_lossy().into_owned();
            let started = self
                .tabs
                .get(self.active)
                .and_then(|t| t.view.as_ref())
                .map(|view| capture_view_png(view, &temp, move |ok| {
                    let _ = proxy
                        .send_event(UserEvent::ScreenshotDone(token, ok, temp_event));
                }))
                .unwrap_or(false);
            if !started {
                self.screenshot_job = None;
                let _ = std::fs::remove_file(&temp);
                native::show_toast(
                    self.hwnd,
                    &screenshot_status_label(
                        en,
                        "failed",
                        if en {
                            "The page could not be captured."
                        } else {
                            "Halaman tidak bisa ditangkap."
                        },
                    ),
                );
            }
        }

        /// Hasil CapturePreview host. Token basi (job sudah
        /// dibatalkan) hanya membuang berkas sementaranya
        /// tanpa label. Gagal membuang berkas sementara
        /// dan berlabel alasan. Sukses dipindah atomik ke
        /// target, lalu label tersimpan hanya sesudah
        /// berkas final ada dan ukurannya di atas nol.
        fn finish_screenshot(&mut self, token: u64, ok: bool, temp: &str) {
            let en = self.store.settings.lang == "en";
            let current = self
                .screenshot_job
                .as_ref()
                .map(|job| job.token == token)
                .unwrap_or(false);
            if !current {
                let _ = std::fs::remove_file(temp);
                return;
            }
            let job = self.screenshot_job.take().expect("job tangkapan layar");
            let fail = |app: &App, reason: &str| {
                let _ = std::fs::remove_file(&job.temp);
                native::show_toast(
                    app.hwnd,
                    &screenshot_status_label(en, "failed", reason),
                );
            };
            if !ok {
                fail(
                    self,
                    if en {
                        "The page could not be captured."
                    } else {
                        "Halaman tidak bisa ditangkap."
                    },
                );
                return;
            }
            let size = std::fs::metadata(&job.temp).map(|m| m.len()).unwrap_or(0);
            if size == 0 || size > SCREENSHOT_MAX_BYTES {
                fail(
                    self,
                    if en {
                        "The resulting file was empty or too large."
                    } else {
                        "Berkas hasil kosong atau terlalu besar."
                    },
                );
                return;
            }
            // Pindah atomik dalam folder yang sama; di
            // Windows rename menggantikan target yang
            // sudah diperingatkan dialog/konfirmasi.
            if std::fs::rename(&job.temp, &job.target).is_err() {
                fail(
                    self,
                    if en {
                        "The file could not be written to that folder."
                    } else {
                        "Berkas tidak bisa ditulis ke folder itu."
                    },
                );
                return;
            }
            let final_size =
                std::fs::metadata(&job.target).map(|m| m.len()).unwrap_or(0);
            if final_size == 0 {
                let _ = std::fs::remove_file(&job.target);
                native::show_toast(
                    self.hwnd,
                    &screenshot_status_label(
                        en,
                        "failed",
                        if en {
                            "The resulting file was empty."
                        } else {
                            "Berkas hasil kosong."
                        },
                    ),
                );
                return;
            }
            let name = job
                .target
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            native::show_toast(
                self.hwnd,
                &screenshot_status_label(en, "saved", &name),
            );
        }

        /// Jaga job tangkapan layar tiap tick sync: tab
        /// ditutup atau navigasi ke URL lain sebelum
        /// selesai membatalkan job (berkas sementara
        /// dibuang, hasil yang datang sesudahnya basi),
        /// lewat batas waktu juga gagal jujur. Pindah tab
        /// saja tidak membatalkan.
        fn check_screenshot_job(&mut self) {
            let Some(job) = &self.screenshot_job else {
                return;
            };
            let tab_ok = self
                .tabs
                .iter()
                .any(|t| t.id == job.tab_id && t.url == job.url && t.view.is_some());
            let timed_out =
                job.started.elapsed() > Duration::from_secs(SCREENSHOT_TIMEOUT_SECS);
            if tab_ok && !timed_out {
                return;
            }
            let job = self.screenshot_job.take().expect("job tangkapan layar");
            let _ = std::fs::remove_file(&job.temp);
            let en = self.store.settings.lang == "en";
            native::show_toast(
                self.hwnd,
                &screenshot_status_label(
                    en,
                    if timed_out { "timeout" } else { "tab_gone" },
                    "",
                ),
            );
        }

        fn close_panel(&mut self) {
            self.set_panel(Panel::None);
        }

        /// Buka panel cari tab dari menu (tanpa shortcut):
        /// kueri mulai kosong, saran alamat dimatikan, bilah
        /// alamat dikosongkan dan difokuskan jadi kolom
        /// saring. Daftar awal semua tab sejenis tab aktif
        /// urutan strip, dihitung panel_rows saat sync.
        fn open_tab_search(&mut self) {
            self.dismiss_permission_asks();
            self.clear_suggestions();
            self.clear_tab_search();
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.clear_reader();
            self.clear_site_info();
            self.clear_qr();
            self.panel = Panel::Tabs;
            native::begin_tab_search();
        }

        /// Klik/Enter baris panel cari tab: baris dipetakan
        /// ke indeks tab asli render terakhir dan id-nya
        /// dicek, tab yang sudah tertutup/bergeser tidak
        /// membuat crash dan tidak mengaktifkan tab lain.
        /// Baris "tidak ada tab cocok" tidak punya indeks,
        /// kliknya tidak melakukan apa-apa. Tab aktif
        /// sendiri cuma menutup panel tanpa reload dan
        /// tanpa membangunkan apa pun; tab lain diaktifkan
        /// biasa (tab tidur bangun, grup terlipat terbuka).
        fn click_tab_search_row(
            &mut self,
            window: &tao::window::Window,
            row: usize,
            w: f64,
            h: f64,
        ) {
            let Some(&id) = self.tab_search_ids.get(row) else {
                return;
            };
            self.open_tab_search_id(window, id, w, h);
        }

        /// Enter panel cari tab: lompat ke tab yang disorot
        /// menurut id-nya (awal: hasil pertama), panel
        /// tutup lewat activate/close_panel. Hasil kosong
        /// tidak melakukan apa-apa, panel tetap terbuka.
        fn enter_tab_search(
            &mut self,
            window: &tao::window::Window,
            w: f64,
            h: f64,
        ) {
            let Some(row) = tab_search_highlight_row(
                &self.tab_search_ids,
                self.tab_search_highlight,
            ) else {
                return;
            };
            let id = self.tab_search_ids[row];
            self.open_tab_search_id(window, id, w, h);
        }

        /// Panah atas/bawah panel cari tab: sorotan pindah
        /// satu hasil (memutar), fokus dan teks tetap di
        /// kolom cari, tab yang disorot tidak dibangunkan
        /// dan tidak diaktifkan (masukan Hathor/Frigg).
        fn move_tab_search_highlight(&mut self, down: bool) {
            let current = tab_search_highlight_row(
                &self.tab_search_ids,
                self.tab_search_highlight,
            );
            if let Some(row) = tab_search_highlight_move(
                current,
                self.tab_search_ids.len(),
                down,
            ) {
                self.tab_search_highlight = Some(self.tab_search_ids[row]);
            }
        }

        /// Buka tab panel cari tab menurut id stabilnya:
        /// daftar yang bergeser sesudah render tidak
        /// membuat klik/Enter mengenai tab lain; tab yang
        /// sudah tertutup tidak melakukan apa-apa.
        fn open_tab_search_id(
            &mut self,
            window: &tao::window::Window,
            id: u64,
            w: f64,
            h: f64,
        ) {
            let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
                return;
            };
            if index == self.active {
                self.close_panel();
                if self.tabs[index].url == HOME_URL
                    || self.tabs[index].view.is_none()
                {
                    native::focus_addr(false);
                } else if let Some(view) = &self.tabs[index].view {
                    let _ = view.focus();
                }
                return;
            }
            self.activate(window, index, w, h);
        }

        /// Saran alamat saat mengetik: bookmark + riwayat
        /// profil aktif saja, lokal tanpa jaringan dan tanpa
        /// saran mesin pencari, maks 8, pindai terbatas di
        /// address_suggestions. Tab privat dan sekali pakai
        /// tidak dapat saran sama sekali, termasuk bookmark
        /// (kontrak Athena menang atas usul bookmark tetap
        /// tampil di privat). Mode cari/ganti nama ditahan
        /// native, tidak pernah sampai sini.
        fn address_edited(&mut self, text: &str) {
            // Panel cari tab: ketikan bilah alamat menyaring
            // daftar tab, bukan saran alamat dan tidak
            // pernah menavigasi. Berlaku juga di tab privat/
            // Sekali Pakai (panelnya hanya tab sejenis itu),
            // kueri maks 128 karakter dan memori saja.
            if self.panel == Panel::Tabs {
                self.tab_search_query = text
                    .chars()
                    .take(MAX_TAB_SEARCH_QUERY_CHARS)
                    .collect();
                // Saringan berubah: sorotan kembali ke
                // hasil pertama daftar yang baru.
                self.tab_search_highlight = None;
                self.clear_suggestions();
                return;
            }
            // Kolom cari bookmark: ketikan menyaring panel
            // Bookmark profil aktif di memori, bukan saran
            // alamat dan tidak pernah menavigasi/mencari
            // internet. Kata kunci maks 200 karakter.
            if self.panel == Panel::Bookmarks && self.bookmark_search_active {
                self.bookmark_search_query = text
                    .chars()
                    .take(MAX_BOOKMARK_SEARCH_QUERY_CHARS)
                    .collect();
                // Mengubah saringan membatalkan konfirmasi
                // hapus satu bookmark yang dipersenjatai.
                self.bookmark_delete_confirm = None;
                self.clear_suggestions();
                return;
            }
            // Kolom cari riwayat: ketikan menyaring panel
            // Riwayat profil aktif di memori, bukan saran
            // alamat dan tidak pernah menavigasi/mencari
            // internet. Kata kunci maks 200 karakter.
            if self.panel == Panel::History && self.history_search_active {
                self.history_search_query = text
                    .chars()
                    .take(MAX_HISTORY_SEARCH_QUERY_CHARS)
                    .collect();
                // Mengubah saringan membatalkan konfirmasi
                // hapus satu entri dan ekspor riwayat yang
                // dipersenjatai.
                self.history_delete_confirm = None;
                self.history_export_confirm = false;
                self.clear_suggestions();
                return;
            }
            // Kolom cari daftar bacaan: ketikan menyaring
            // panel Daftar bacaan profil aktif di memori
            // (bareng pilihan statusnya), bukan saran
            // alamat dan tidak pernah menavigasi/mencari
            // internet. Kata kunci maks 200 karakter dan
            // hanya di memori panel.
            if self.panel == Panel::ReadingList && self.reading_search_active {
                self.reading_search_query = text
                    .chars()
                    .take(MAX_READING_SEARCH_QUERY_CHARS)
                    .collect();
                self.clear_suggestions();
                return;
            }
            let Some(tab) = self.tabs.get(self.active) else {
                self.clear_suggestions();
                return;
            };
            if tab.kind != Kind::Normal || self.panel != Panel::None {
                self.clear_suggestions();
                return;
            }
            let tab_id = tab.id;
            // Referensi saja, tanpa kloning string, dan
            // dibatasi batas pindai yang sama supaya ketikan
            // tidak mengalokasi sebesar isi file data.
            let bookmarks: Vec<(&str, &str)> = self
                .store
                .bookmarks
                .iter()
                .take(MAX_SUGGESTION_BOOKMARK_SCAN)
                .map(|b| (b.title.as_str(), b.url.as_str()))
                .collect();
            let history_skip = self
                .store
                .history
                .len()
                .saturating_sub(MAX_SUGGESTION_HISTORY_SCAN);
            let history: Vec<(&str, &str, u64)> = self
                .store
                .history
                .iter()
                .skip(history_skip)
                .map(|h| (h.title.as_str(), h.url.as_str(), h.at_unix))
                .collect();
            // Ikon ditempel sekali saat daftar dihitung,
            // hanya dari cache memori profil aktif (peek,
            // tanpa unduh/fetch dan tanpa menyentuh LRU);
            // belum dibuka sesi ini berarti None dan native
            // menggambar penanda netral di slot yang sama.
            // Tab privat/sekali pakai sudah tertahan di atas,
            // jadi ikon cache tidak pernah bocor ke sana.
            let found = address_suggestions(
                text,
                &bookmarks,
                &history,
                MAX_ADDRESS_SUGGESTIONS,
            );
            let mut suggestions = Vec::with_capacity(found.len());
            for s in found {
                let favicon =
                    suggestion_favicon(&self.favicon_cache, &self.profile, &s.url);
                // Host asli dihitung saat tampil saja di
                // RAM bila nama pengguna menyerupai
                // domain tepercaya, supaya label saran
                // menyebut host asli paling depan dan
                // panel sempit memotong nama pengguna/
                // path lebih dulu (frigg, khonsu).
                let display_url = display_url_with(
                    &s.url,
                    self.store.settings.always_punycode,
                );
                let real_host = deceptive_username_host(&s.url)
                    .map(|host| host_of(&display_url).unwrap_or(host));
                suggestions.push(SuggestionSnap {
                    title: s.title,
                    display_url,
                    real_host,
                    url: s.url,
                    bookmarked: s.bookmarked,
                    favicon,
                });
            }
            self.suggestions = suggestions;
            self.suggestions_tab = Some(tab_id);
        }

        fn navigate_active(&mut self, window: &tao::window::Window, input: &str, w: f64, h: f64) {
            // Navigasi yang diketik membatalkan persetujuan
            // klik pertama bookmark privat/sekali pakai:
            // alamat tujuan bukan alamat yang diperingatkan
            // (Hermod), walau nanti kembali ke alamat lama.
            self.private_bookmark_pending = None;
            self.clear_suggestions();
            // view-source: skema selain http/https yang diketik
            // manual ditolak di tempat: toast singkat, tab dan
            // draft kolom alamat tidak berubah, bukan pencarian.
            if matches!(typed_view_source(input), Some(ViewSourceInput::Rejected)) {
                native::show_toast(
                    self.hwnd,
                    if self.store.settings.lang == "en" {
                        "Source unavailable"
                    } else {
                        "Sumber tidak tersedia"
                    },
                );
                return;
            }
            // Enter tanpa suntingan pada tampilan bersih
            // (kata sandi tersembunyi) memuat ulang alamat
            // tersimpan utuh, bukan menavigasi ke teks
            // tampilan yang kehilangan kredensial (uzume).
            // Tab tidur dibangunkan dengan alamat tersimpan
            // yang sama, tidak ditimpa teks tampilan.
            let unchanged = self.tabs.get(self.active).is_some_and(|tab| {
                unchanged_display_enter(input, &tab.url, self.store.settings.always_punycode)
            });
            if unchanged {
                self.close_panel();
                if self.tabs[self.active].view.is_some() {
                    self.reload_active(window, false, w, h);
                    if let Some(view) = &self.tabs[self.active].view {
                        let _ = view.focus();
                    }
                } else {
                    let index = self.active;
                    self.activate(window, index, w, h);
                }
                return;
            }
            let url = normalize_input_with(input, &self.store.settings.search_engine);
            let index = self.active;
            // Tujuan yang pasti ditolak handler navigasi
            // (skema tidak diizinkan / domain iklan saat
            // adblock menyala) ditolak di tempat: alamat
            // tab tidak di-commit, sesi tidak ditulis,
            // toast penolakan tanpa URL.
            // Pengecualian dinilai dari situs halaman
            // tab aktif yang sedang tampil dan dari host
            // tujuannya sendiri, sama dengan handler
            // navigasi: dari situs yang dikecualikan
            // tujuan iklan/tracker boleh dibuka, dan
            // domain terblokir yang sudah dikecualikan
            // boleh dibuka langsung lewat alamat/bookmark
            // (termasuk dari beranda/tab tidur tab
            // normal; handler navigasi melisensikan
            // dokumen pertamanya). Tab privat/Sekali
            // Pakai tidak pernah memakai pengecualian
            // tersimpan.
            let adblock_excepted = self.tabs.get(index).is_some_and(|tab| {
                tab.kind == Kind::Normal
                    && ((tab.view.is_some()
                        && adblock_exception_entry_for_host(
                            &self.adblock_exceptions.borrow(),
                            &tab.adblock.host.borrow(),
                        )
                        .is_some())
                        || host_of(&url).is_some_and(|target_host| {
                            adblock_exception_entry_for_host(
                                &self.adblock_exceptions.borrow(),
                                &target_host,
                            )
                            .is_some()
                        }))
            });
            if url != HOME_URL
                && (!nav_allowed(&url)
                    || (self.adblock_on.get()
                        && !adblock_excepted
                        && is_blocked_url(&url)))
            {
                let en = self.store.settings.lang == "en";
                native::show_toast(
                    self.hwnd,
                    nav_blocked_label(en, nav_allowed(&url)),
                );
                return;
            }
            self.close_panel();
            if url == HOME_URL {
                // Pulang ke beranda native: renderer dimatikan,
                // favicon situs lama dibuang ke penanda netral.
                self.tabs[index].view = None;
                self.tabs[index].url = HOME_URL.into();
                self.tabs[index].title = "Tab baru".into();
                self.tabs[index].favicon = None;
                self.tabs[index].favicon_origin = None;
                self.tabs[index].favicon_watermark = favicon_watermark_now();
                self.layout(w, h);
                native::focus_addr(false);
                self.save_session();
                return;
            }
            if self.tabs[index].view.is_none() {
                // Beranda/tab tidur: alamat tujuan sudah
                // lolos cek blokir di atas dan jadi alamat
                // bangunnya; Nav meng-commit ulang yang
                // sama saat navigasi benar-benar mulai.
                self.tabs[index].url = url;
                self.activate(window, index, w, h);
                return;
            }
            // Webview hidup: jangan commit alamat sebelum
            // Nav. Kalau navigasi ditolak/redirect gagal,
            // bilah alamat tetap menunjuk halaman yang
            // benar-benar tampil; Nav yang meng-commit
            // dan Loaded yang menyimpan sesi.
            if let Some(view) = &self.tabs[index].view {
                let _ = view.load_url(&url);
                let _ = view.focus();
            }
            self.layout(w, h);
        }

        /// Simpan gagal harus bunyi, bukan diam: toast
        /// sekali per rentetan gagal, reset saat lolos.
        fn note_save(&mut self, ok: bool) {
            if ok {
                self.save_fail_notified = false;
            } else if !self.save_fail_notified {
                self.save_fail_notified = true;
                let en = self.store.settings.lang == "en";
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Could not save to disk. Check free space / folder access."
                    } else {
                        "Gagal menyimpan ke disk. Cek ruang kosong / akses folder."
                    },
                );
            }
        }

        fn save_settings(&mut self) {
            let ok = self.store.save_settings();
            self.note_save(ok);
        }

        fn save_bookmarks(&mut self) {
            let ok = self.store.save_bookmarks();
            self.note_save(ok);
        }

        /// Jadwalkan simpan sesi+riwayat rute SPA satu
        /// tab sesudah debounce. Hanya tab normal
        /// http/https; privat/sekali pakai tidak pernah
        /// masuk riwayat/sesi lewat rute SPA.
        fn schedule_source_save(&mut self, tab_id: u64, url: &str) {
            let normal = self
                .tabs
                .iter()
                .find(|t| t.id == tab_id)
                .map(|t| t.kind == Kind::Normal)
                .unwrap_or(false);
            if !normal
                || !(url.starts_with("http://") || url.starts_with("https://"))
            {
                return;
            }
            self.source_save_pending.retain(|(id, _, _)| *id != tab_id);
            self.source_save_pending
                .push((tab_id, canonical_url(url), Instant::now()));
        }

        /// Tulis rute SPA yang debounce-nya sudah lewat
        /// (atau semua bila `semua`, mis. jendela mau
        /// tutup): riwayat sekali per rute terakhir +
        /// sesi. Entri basi (tab tutup, alamat sudah
        /// bergeser lagi, skip_history_once muatan awal
        /// belum terkonsumsi Loaded) dibuang tanpa
        /// mencatat.
        fn flush_source_saves(&mut self, semua: bool) {
            if self.source_save_pending.is_empty() {
                return;
            }
            let mut due: Vec<(u64, String)> = Vec::new();
            self.source_save_pending.retain(|(id, url, sejak)| {
                if semua || source_save_due(sejak.elapsed().as_millis() as u64) {
                    due.push((*id, url.clone()));
                    false
                } else {
                    true
                }
            });
            if due.is_empty() {
                return;
            }
            let mut recorded = false;
            for (tab_id, url) in due {
                let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
                    continue;
                };
                if tab.kind != Kind::Normal
                    || tab.url != url
                    || tab.skip_history_once
                {
                    continue;
                }
                let title = tab.title.clone();
                self.store.add_history(&title, &url, now_unix());
                recorded = true;
            }
            if recorded {
                let ok = self.store.save_history();
                self.note_save(ok);
            }
            self.save_session();
        }

        fn save_session(&mut self) {
            self.save_session_inner(false);
        }

        /// Tutup bersih jendela: sesi disimpan, cadangan
        /// diputar, penanda berjalan ditandai clean/dihapus
        /// paling akhir, jadi start berikutnya tahu sesi ini
        /// ditutup bersih dan bukan crash.
        fn save_session_clean(&mut self) {
            self.save_session_inner(true);
        }

        fn save_session_inner(&mut self, clean: bool) {
            if self.restoring {
                return;
            }
            self.store.session = Session {
                tabs: self
                    .tabs
                    .iter()
                    .filter(|t| t.kind == Kind::Normal)
                    .map(|t| SessionTab {
                        title: t.title.clone(),
                        url: canonical_url(&t.url),
                        pinned: t.pinned,
                        muted: t.muted && t.url != HOME_URL,
                        group: if can_group_tab(t.kind.as_str(), &t.url, t.pinned) {
                            t.group.clone()
                        } else {
                            None
                        },
                    })
                    .collect(),
                collapsed_groups: self.collapsed_groups.clone(),
                active: self
                    .tabs
                    .iter()
                    .take(self.active + 1)
                    .filter(|t| t.kind == Kind::Normal)
                    .count()
                    .saturating_sub(1),
            };
            // Hanya tab normal yang masuk sesi (saringan di
            // atas), jadi tab privat/sekali pakai tidak
            // pernah ikut sesi pulihan sesudah crash.
            let ok = if clean {
                self.store.save_session_clean()
            } else {
                self.store.save_session()
            };
            self.note_save(ok);
        }

        /// Bookmark semua tab normal sekaligus (Ctrl+Shift+D):
        /// tab privat, sekali pakai, dan beranda tidak ikut
        /// (masukan Athena, jangan sampai tab privat tercatat
        /// tanpa sadar); tab tidur tidak dibangunkan, cukup
        /// URL+judul yang sudah disimpan shell.
        fn bookmark_all_tabs(&mut self) {
            let tabs: Vec<(String, String)> = self
                .tabs
                .iter()
                .filter(|t| t.kind == Kind::Normal && t.url != HOME_URL)
                .map(|t| (t.title.clone(), t.url.clone()))
                .collect();
            self.store.bookmark_tabs(&tabs);
            self.clear_bookmark_search();
            self.clear_history_search();
            self.clear_reading_search();
            self.set_panel(Panel::Bookmarks);
        }

        /// Bintang dan Ctrl+D lewat sini (Skadi, tanpa
        /// shortcut baru): tab normal persis perilaku lama,
        /// menghapus bookmark yang sudah ada selalu satu
        /// klik tanpa peringatan (Urd), dan menambah dari
        /// tab privat/sekali pakai wajib dua langkah
        /// (Sif/Hermod) — klik pertama hanya toast
        /// peringatan jujur dua bahasa dan tidak menyimpan
        /// apa pun, klik kedua pada tab, profil, jenis, dan
        /// alamat persis yang sama dalam 30 detik baru
        /// menyimpan + toast tersimpan. Persetujuan klik
        /// pertama memori saja; ganti tab, alamat berubah,
        /// tab ditutup, dan kedaluwarsa membatalkannya.
        /// Nol proses/renderer/fetch baru.
        fn toggle_bookmark_active(&mut self) {
            let Some(tab) = self.tabs.get(self.active) else {
                return;
            };
            let (tab_id, kind, title, url) =
                (tab.id, tab.kind, tab.title.clone(), tab.url.clone());
            if url == HOME_URL {
                return;
            }
            let pending = self
                .private_bookmark_pending
                .as_ref()
                .map(|(armed, armed_at)| (armed, armed_at.elapsed().as_secs()));
            let action = private_bookmark_decision(
                kind.as_str(),
                self.store.is_bookmarked(&url),
                pending,
                tab_id,
                &url,
                &self.profile,
            );
            let en = self.store.settings.lang == "en";
            match action {
                PrivateBookmarkAction::Warn => {
                    self.private_bookmark_pending = Some((
                        PrivateBookmarkPending {
                            tab_id,
                            kind: kind.as_str().into(),
                            url,
                            profile: self.profile.clone(),
                        },
                        Instant::now(),
                    ));
                    native::show_toast(
                        self.hwnd,
                        private_bookmark_warning_label(en, kind.as_str()),
                    );
                }
                PrivateBookmarkAction::SaveConfirmed => {
                    self.private_bookmark_pending = None;
                    self.store.toggle_bookmark(&title, &url);
                    self.save_bookmarks();
                    native::show_toast(self.hwnd, private_bookmark_saved_label(en));
                }
                PrivateBookmarkAction::SaveNormal | PrivateBookmarkAction::Remove => {
                    self.private_bookmark_pending = None;
                    self.store.toggle_bookmark(&title, &url);
                    self.save_bookmarks();
                }
            }
        }

        /// Label penolakan edit bookmark, dua bahasa. Semua
        /// penolakan berarti bookmark lama utuh.
        fn bookmark_edit_error_label(&self, err: BookmarkEditError) -> String {
            let en = self.store.settings.lang == "en";
            match (err, en) {
                (BookmarkEditError::TitleEmpty, true) => {
                    "Title must not be empty. Bookmark unchanged.".into()
                }
                (BookmarkEditError::TitleEmpty, false) => {
                    "Judul tidak boleh kosong. Bookmark tidak diubah.".into()
                }
                (BookmarkEditError::TitleTooLong, true) => format!(
                    "Title is too long (max {MAX_BOOKMARK_TITLE_CHARS} characters). Bookmark unchanged."
                ),
                (BookmarkEditError::TitleTooLong, false) => format!(
                    "Judul terlalu panjang (maks {MAX_BOOKMARK_TITLE_CHARS} karakter). Bookmark tidak diubah."
                ),
                (BookmarkEditError::UrlInvalid, true) => {
                    "Invalid address. Bookmark unchanged.".into()
                }
                (BookmarkEditError::UrlInvalid, false) => {
                    "Alamat tidak sah. Bookmark tidak diubah.".into()
                }
                (BookmarkEditError::UrlDuplicate, true) => {
                    "A bookmark with this address already exists. Nothing was changed.".into()
                }
                (BookmarkEditError::UrlDuplicate, false) => {
                    "Bookmark dengan alamat ini sudah ada. Tidak ada yang diubah.".into()
                }
                (BookmarkEditError::NotFound, true) => {
                    "Bookmark not found. Nothing was changed.".into()
                }
                (BookmarkEditError::NotFound, false) => {
                    "Bookmark tidak ditemukan. Tidak ada yang diubah.".into()
                }
                (BookmarkEditError::SaveFailed, true) => {
                    "Could not save. Bookmark unchanged.".into()
                }
                (BookmarkEditError::SaveFailed, false) => {
                    "Gagal menyimpan. Bookmark tidak diubah.".into()
                }
            }
        }

        /// Konfirmasi hapus bookmark yang lewat batas
        /// beberapa detik batal sendiri; dipanggil tiap
        /// sync dan sebelum klik baris panel dinilai,
        /// jadi klik sesudah kedaluwarsa adalah klik
        /// pertama lagi, bukan penghapusan.
        fn expire_bookmark_delete_confirm(&mut self) {
            if let Some((_, _, _, armed_at)) = &self.bookmark_delete_confirm {
                if !bookmark_delete_confirm_active(armed_at.elapsed().as_secs()) {
                    self.bookmark_delete_confirm = None;
                }
            }
        }

        /// Klik baris panel Bookmark: baris 0 "Cari
        /// bookmark" mengubah kolom alamat jadi kolom
        /// cari (ketikan menyaring langsung, Enter
        /// selesai, Esc keluar saringan), baris
        /// "Urutkan bookmark" membuka/menutup lima
        /// pilihan urutan tampilan, baris "Hapus
        /// saringan" selama saringan aktif, lalu tiga
        /// baris per hasil (judul buat membuka, Edit
        /// buat mengedit judul dan alamat di kolom
        /// alamat yang sama, "Hapus bookmark" buat
        /// menghapus satu bookmark itu, tanpa shortcut
        /// baru dan nol renderer/proses/fetch baru).
        /// Memilih urutan hanya menyimpan settings profil
        /// aktif: bookmarks.json tidak ditulis ulang,
        /// ekspor tetap urutan tersimpan, dan saringan
        /// yang aktif tetap aktif dengan hasil yang sama.
        /// Baris hasil dipetakan ke indeks bookmark asli
        /// render terakhir dan pasangan judul/alamatnya
        /// dicek, jadi membuka, mengedit, atau menghapus
        /// hasil tersaring+terurut selalu mengenai
        /// bookmark yang terlihat itu, bukan posisi
        /// tampilnya. Alamat divalidasi ulang saat
        /// dibuka: entri hasil edit tangan berskema
        /// berbahaya atau beruserinfo tidak pernah
        /// dinavigasikan. Selama editor jalan klik baris
        /// diabaikan, Esc/Batal yang membatalkan.
        /// Saringan tetap berlaku selama edit; sesudah
        /// simpan hasil dinilai ulang panel_rows, jadi
        /// bookmark yang tidak cocok lagi hilang dari
        /// hasil dan hitungan diperbarui, panel tetap
        /// terbuka dan kata kunci tetap.
        /// Hapus satu bookmark dua klik di baris hapusnya
        /// sendiri, pola hapus satu entri riwayat: klik
        /// pertama hanya mempersenjatai konfirmasi di
        /// baris yang sama ("Hapus bookmark ini?" plus
        /// keterangan riwayat/cookie/cache tidak ikut),
        /// klik kedua dalam beberapa detik menghapus
        /// tepat bookmark itu saja dari profil aktif dan
        /// menyimpannya ke disk, panel, kueri, dan
        /// urutan tetap, hitungan dinilai ulang render
        /// berikutnya, dan hasil saringan yang jadi
        /// kosong tampil jujur dengan fokus kembali ke
        /// kolom cari. Klik hapus tidak pernah membuka
        /// halaman. Duplikat alamat sama judul beda
        /// hanya satu yang hilang, daftar bergeser tidak
        /// menghapus bookmark lain, target yang sudah
        /// hilang/berubah tidak melakukan apa-apa selain
        /// daftar disegarkan (gagal simpan jujur gagal).
        /// Klik baris lain, ubah saringan/urutan, Esc,
        /// tutup panel, ganti profil, aksi lain, dan
        /// lewat beberapa detik membatalkan konfirmasi.
        /// Saran bookmark yang terhapus hilang seketika
        /// karena saran membaca daftar yang sama; saran
        /// riwayat alamat yang sama boleh tetap.
        fn click_bookmark_row(
            &mut self,
            window: &tao::window::Window,
            row: usize,
            w: f64,
            h: f64,
        ) {
            if self.bookmark_edit.is_some() {
                return;
            }
            self.expire_bookmark_delete_confirm();
            let filter_active = !self.bookmark_search_query.trim().is_empty();
            let Some(kind) = bookmark_panel_row(
                row,
                self.bookmark_search_indices.len(),
                filter_active,
                self.bookmark_sort_open,
            ) else {
                // Klik di luar daftar adalah klik baris
                // lain: konfirmasi batal.
                self.bookmark_delete_confirm = None;
                return;
            };
            match kind {
                BookmarkPanelRow::Search => {
                    self.bookmark_delete_confirm = None;
                    self.clear_suggestions();
                    self.bookmark_sort_open = false;
                    self.bookmark_search_active = true;
                    let query = self.bookmark_search_query.clone();
                    native::begin_bookmark_search(&query);
                }
                BookmarkPanelRow::SortToggle => {
                    self.bookmark_delete_confirm = None;
                    self.clear_suggestions();
                    self.bookmark_sort_open = !self.bookmark_sort_open;
                }
                BookmarkPanelRow::SortOption(sort) => {
                    self.bookmark_delete_confirm = None;
                    self.clear_suggestions();
                    // Urutan tampilan saja: hanya settings
                    // profil aktif yang ditulis, daftar
                    // bookmark dan saringan tidak disentuh.
                    self.store.settings.bookmark_sort = sort;
                    self.save_settings();
                    self.bookmark_sort_open = false;
                }
                BookmarkPanelRow::SortNote => {
                    self.bookmark_delete_confirm = None;
                }
                BookmarkPanelRow::ClearFilter => {
                    // Kembali panel penuh tanpa navigasi dan
                    // tanpa mengubah bookmark apa pun;
                    // konfirmasi hapus ikut batal.
                    self.clear_bookmark_search();
                }
                BookmarkPanelRow::Empty => {
                    self.bookmark_delete_confirm = None;
                }
                BookmarkPanelRow::Delete(pos) => {
                    let en = self.store.settings.lang == "en";
                    let (Some(&index), Some((title, url))) = (
                        self.bookmark_search_indices.get(pos),
                        self.bookmark_search_keys.get(pos),
                    ) else {
                        // Baris sudah hilang duluan: tidak
                        // melakukan apa-apa, daftar
                        // disegarkan render berikutnya.
                        self.bookmark_delete_confirm = None;
                        return;
                    };
                    let (title, url) = (title.clone(), url.clone());
                    let armed = matches!(
                        &self.bookmark_delete_confirm,
                        Some((i, t, u, _)) if *i == index && *t == title && *u == url
                    );
                    if armed {
                        // Klik kedua di baris yang sama:
                        // hapus tepat bookmark itu saja.
                        // Panel tetap terbuka, kueri dan
                        // urutan tetap, hitungan dan hasil
                        // kosong dinilai ulang render
                        // berikutnya.
                        self.bookmark_delete_confirm = None;
                        self.clear_suggestions();
                        let ok = self.store.remove_bookmark(index, &title, &url);
                        native::show_toast(
                            self.hwnd,
                            match (ok, en) {
                                (true, true) => "Bookmark deleted",
                                (true, false) => "Bookmark dihapus",
                                (false, true) => "Failed to delete bookmark.",
                                (false, false) => "Gagal menghapus bookmark.",
                            },
                        );
                        if ok && filter_active {
                            // Hapus hasil saringan terakhir:
                            // hasil kosong jujur, kueri dan
                            // urutan tetap, panel tidak
                            // navigasi, fokus kolom cari.
                            let refs: Vec<(&str, &str)> = self
                                .store
                                .bookmarks
                                .iter()
                                .map(|b| (b.title.as_str(), b.url.as_str()))
                                .collect();
                            if filter_bookmarks(&refs, &self.bookmark_search_query)
                                .is_empty()
                            {
                                self.bookmark_search_active = true;
                                let query = self.bookmark_search_query.clone();
                                native::begin_bookmark_search(&query);
                            }
                        }
                    } else {
                        // Klik pertama hanya mempersenjatai
                        // konfirmasi di baris ini; baris
                        // lain yang tadinya dipersenjatai
                        // batal. Belum ada yang dihapus dan
                        // halaman tidak dibuka.
                        self.bookmark_delete_confirm =
                            Some((index, title, url, Instant::now()));
                        self.clear_suggestions();
                    }
                }
                BookmarkPanelRow::Open(pos) | BookmarkPanelRow::Edit(pos) => {
                    self.bookmark_delete_confirm = None;
                    let (Some(&index), Some((title, url))) = (
                        self.bookmark_search_indices.get(pos),
                        self.bookmark_search_keys.get(pos),
                    ) else {
                        return;
                    };
                    let refs: Vec<(&str, &str)> = self
                        .store
                        .bookmarks
                        .iter()
                        .map(|b| (b.title.as_str(), b.url.as_str()))
                        .collect();
                    let Some(index) =
                        resolve_bookmark_index(&refs, index, title, url)
                    else {
                        return;
                    };
                    let bookmark = self.store.bookmarks[index].clone();
                    if matches!(kind, BookmarkPanelRow::Edit(_)) {
                        self.clear_suggestions();
                        self.bookmark_sort_open = false;
                        // Kolom alamat pindah dari cari ke
                        // editor; kata kunci tetap disimpan
                        // di memori buat menilai ulang hasil.
                        self.bookmark_search_active = false;
                        self.bookmark_edit = Some(BookmarkEditState {
                            index,
                            stage: BookmarkEditStage::Title,
                            title: String::new(),
                        });
                        native::set_bookmark_edit_mode(&bookmark.title);
                        return;
                    }
                    if reading_list_url_ok(&bookmark.url) {
                        // Skema huruf besar (edit tangan) tetap dibuka
                        // sebagai alamat, bukan pencarian. Navigasi
                        // menutup panel dan membersihkan saringan.
                        let url = match bookmark.url.split_once("://") {
                            Some((scheme, rest)) => {
                                format!("{}://{rest}", scheme.to_ascii_lowercase())
                            }
                            None => bookmark.url.clone(),
                        };
                        self.navigate_active(window, &url, w, h);
                    } else {
                        native::show_toast(
                            self.hwnd,
                            if self.store.settings.lang == "en" {
                                "This link cannot be opened"
                            } else {
                                "Tautan ini tidak bisa dibuka"
                            },
                        );
                    }
                }
            }
        }

        /// Buka satu entri riwayat yang terlihat di
        /// panel (hasil saringan maupun bagian Lanjut
        /// baca): tigaan judul/alamat/waktu render
        /// terakhir dicek ke daftar sekarang, jadi
        /// daftar bergeser tidak membuka entri lain,
        /// dan alamat divalidasi ulang sebelum
        /// navigasi (skema berbahaya atau beruserinfo
        /// hasil edit tangan tidak pernah dibuka).
        /// Membuka di tab aktif yang sama dan menutup
        /// panel lewat navigate_active.
        fn open_history_entry(
            &mut self,
            window: &tao::window::Window,
            index: usize,
            title: &str,
            url: &str,
            at_unix: u64,
            w: f64,
            h: f64,
        ) {
            let refs: Vec<(&str, &str, u64)> = self
                .store
                .history
                .iter()
                .map(|x| (x.title.as_str(), x.url.as_str(), x.at_unix))
                .collect();
            let Some(index) = resolve_history_index(&refs, index, title, url, at_unix)
            else {
                return;
            };
            let entry = self.store.history[index].clone();
            if reading_list_url_ok(&entry.url) {
                // Skema huruf besar (edit tangan) tetap
                // dibuka sebagai alamat, bukan pencarian.
                // Navigasi menutup panel dan membersihkan
                // saringan.
                let url = match entry.url.split_once("://") {
                    Some((scheme, rest)) => {
                        format!("{}://{rest}", scheme.to_ascii_lowercase())
                    }
                    None => entry.url.clone(),
                };
                self.navigate_active(window, &url, w, h);
            } else {
                native::show_toast(
                    self.hwnd,
                    if self.store.settings.lang == "en" {
                        "This link cannot be opened"
                    } else {
                        "Tautan ini tidak bisa dibuka"
                    },
                );
            }
        }

        /// Klik baris panel Riwayat: baris 0 "Cari
        /// riwayat" mengubah kolom alamat jadi kolom
        /// cari (ketikan menyaring langsung, Enter
        /// selesai, Esc keluar saringan), baris "Hapus
        /// saringan" selama saringan aktif, atau bagian
        /// "Lanjut baca" tanpa saringan (judul bagian
        /// tidak membuka apa pun, tiap halamannya klik
        /// membuka seperti baris riwayat biasa), lalu dua
        /// baris per hasil (buka, lalu "Hapus entri
        /// ini"), pola baris Edit bookmark. Hasil
        /// membuka di tab aktif yang sama seperti klik
        /// riwayat biasa dan menutup panel, tidak pernah
        /// tab baru diam-diam. Baris hasil dipetakan ke
        /// indeks entri asli render terakhir dan tigaan
        /// judul/alamat/waktunya dicek, jadi membuka
        /// atau menghapus hasil tersaring selalu
        /// mengenai entri yang terlihat itu. Alamat
        /// divalidasi ulang saat dibuka: entri hasil
        /// edit tangan berskema berbahaya atau
        /// beruserinfo tidak pernah dinavigasikan.
        /// Hapus satu entri dua klik di baris hapusnya
        /// sendiri: klik pertama hanya mempersenjatai
        /// konfirmasi di baris yang sama (label dan
        /// keterangan cookie/cache/bookmark tidak ikut),
        /// klik kedua menghapus tepat entri itu saja
        /// dari riwayat profil aktif dan menyimpannya
        /// ke disk, panel dan saringan tetap, hitungan
        /// dinilai ulang render berikutnya. Duplikat
        /// persis hanya satu yang hilang, daftar
        /// bergeser tidak menghapus entri lain, target
        /// hilang atau gagal simpan jujur gagal. Klik
        /// baris lain membatalkan konfirmasi; ubah
        /// saringan, tutup panel, dan ganti profil juga.
        /// Nol renderer/proses/fetch baru, tanpa
        /// shortcut baru. Hapus semua riwayat tetap di
        /// Pengaturan.
        fn click_history_row(
            &mut self,
            window: &tao::window::Window,
            row: usize,
            w: f64,
            h: f64,
        ) {
            // Klik baris mana pun membatalkan konfirmasi
            // ekspor riwayat yang dipersenjatai; ekspor
            // hanya jalan dari klik kedua tombolnya.
            self.history_export_confirm = false;
            let filter_active = !self.history_search_query.trim().is_empty();
            let Some(kind) = history_panel_row(
                row,
                self.history_search_indices.len(),
                self.history_continue_indices.len(),
                filter_active,
            ) else {
                // Klik di luar daftar adalah klik baris
                // lain: konfirmasi batal.
                self.history_delete_confirm = None;
                return;
            };
            match kind {
                HistoryPanelRow::Search => {
                    self.history_delete_confirm = None;
                    self.clear_suggestions();
                    self.history_search_active = true;
                    let query = self.history_search_query.clone();
                    native::begin_history_search(&query);
                }
                HistoryPanelRow::ClearFilter => {
                    // Kembali daftar penuh tanpa navigasi
                    // dan tanpa mengubah riwayat apa pun;
                    // konfirmasi hapus ikut batal.
                    self.clear_history_search();
                }
                HistoryPanelRow::Empty => {
                    self.history_delete_confirm = None;
                }
                HistoryPanelRow::ContinueHeader => {
                    // Judul bagian saja: tidak membuka
                    // apa pun, hanya membatalkan konfirmasi
                    // hapus yang dipersenjatai.
                    self.history_delete_confirm = None;
                }
                HistoryPanelRow::Continue(pos) => {
                    self.history_delete_confirm = None;
                    let (Some(&index), Some((title, url, at_unix))) = (
                        self.history_continue_indices.get(pos),
                        self.history_continue_keys.get(pos).cloned(),
                    ) else {
                        return;
                    };
                    self.open_history_entry(window, index, &title, &url, at_unix, w, h);
                }
                HistoryPanelRow::Open(pos) => {
                    self.history_delete_confirm = None;
                    let (Some(&index), Some((title, url, at_unix))) = (
                        self.history_search_indices.get(pos),
                        self.history_search_keys.get(pos).cloned(),
                    ) else {
                        return;
                    };
                    self.open_history_entry(window, index, &title, &url, at_unix, w, h);
                }
                HistoryPanelRow::Delete(pos) => {
                    let en = self.store.settings.lang == "en";
                    let (Some(&index), Some((title, url, at_unix))) = (
                        self.history_search_indices.get(pos),
                        self.history_search_keys.get(pos),
                    ) else {
                        self.history_delete_confirm = None;
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "Failed to delete history entry."
                            } else {
                                "Gagal menghapus entri riwayat."
                            },
                        );
                        return;
                    };
                    let (title, url, at_unix) =
                        (title.clone(), url.clone(), *at_unix);
                    let key = (index, title.clone(), url.clone(), at_unix);
                    if self.history_delete_confirm.as_ref() == Some(&key) {
                        // Klik kedua di baris yang sama:
                        // hapus tepat entri itu saja. Panel
                        // tetap terbuka, saringan dan kueri
                        // tetap, hitungan dan hasil kosong
                        // dinilai ulang render berikutnya.
                        self.history_delete_confirm = None;
                        self.clear_suggestions();
                        let ok = self
                            .store
                            .remove_history_entry(index, &title, &url, at_unix);
                        native::show_toast(
                            self.hwnd,
                            match (ok, en) {
                                (true, true) => "History entry deleted.",
                                (true, false) => "Entri riwayat dihapus.",
                                (false, true) => {
                                    "Failed to delete history entry."
                                }
                                (false, false) => {
                                    "Gagal menghapus entri riwayat."
                                }
                            },
                        );
                    } else {
                        // Klik pertama hanya mempersenjatai
                        // konfirmasi di baris ini; baris
                        // lain yang tadinya dipersenjatai
                        // batal. Belum ada yang dihapus.
                        self.history_delete_confirm = Some(key);
                        self.clear_suggestions();
                    }
                }
            }
        }

        /// Enter di editor bookmark. Tahap judul: judul sah
        /// lanjut ke tahap alamat (alamat lama terisi),
        /// judul tidak sah tetap di editor dengan labelnya
        /// dan ketikan tidak hilang. Tahap alamat adalah
        /// Simpan eksplisit: validasi penuh + tulis berkas
        /// profil aktif saja; berhasil berarti toast
        /// Tersimpan dan panel tetap terbuka, ditolak
        /// berarti label penolakan dan editor tetap terbuka
        /// di alamat yang diketik (kecuali bookmark hilang
        /// atau gagal menulis, editor ditutup).
        fn bookmark_edit_step(&mut self, text: &str) {
            let Some(state) = self.bookmark_edit.as_ref() else {
                native::clear_bookmark_edit_mode();
                return;
            };
            let (index, stage) = (state.index, state.stage);
            match stage {
                BookmarkEditStage::Title => match validate_bookmark_title(text) {
                    Ok(title) => {
                        let Some(url) =
                            self.store.bookmarks.get(index).map(|b| b.url.clone())
                        else {
                            self.bookmark_edit = None;
                            native::clear_bookmark_edit_mode();
                            let label =
                                self.bookmark_edit_error_label(BookmarkEditError::NotFound);
                            native::show_toast(self.hwnd, &label);
                            return;
                        };
                        if let Some(state) = self.bookmark_edit.as_mut() {
                            state.stage = BookmarkEditStage::Url;
                            state.title = title;
                        }
                        native::set_bookmark_edit_mode(&url);
                    }
                    Err(err) => {
                        let label = self.bookmark_edit_error_label(err);
                        native::show_toast(self.hwnd, &label);
                        native::set_bookmark_edit_mode(text);
                    }
                },
                BookmarkEditStage::Url => {
                    let title = state.title.clone();
                    match self.store.edit_bookmark(index, &title, text) {
                        Ok(()) => {
                            self.bookmark_edit = None;
                            native::clear_bookmark_edit_mode();
                            native::show_toast(
                                self.hwnd,
                                if self.store.settings.lang == "en" {
                                    "Saved"
                                } else {
                                    "Tersimpan"
                                },
                            );
                        }
                        Err(err) => {
                            let label = self.bookmark_edit_error_label(err);
                            native::show_toast(self.hwnd, &label);
                            if matches!(
                                err,
                                BookmarkEditError::NotFound
                                    | BookmarkEditError::SaveFailed
                            ) {
                                self.bookmark_edit = None;
                                native::clear_bookmark_edit_mode();
                            } else {
                                native::set_bookmark_edit_mode(text);
                            }
                        }
                    }
                }
            }
        }

        /// Batal edit bookmark: state dibuang, kolom alamat
        /// kembali ke URL tab aktif, panel tetap terbuka,
        /// bookmark tidak diubah apa pun.
        fn cancel_bookmark_edit(&mut self, toast: bool) {
            if self.bookmark_edit.take().is_some() {
                native::clear_bookmark_edit_mode();
                if toast {
                    native::show_toast(
                        self.hwnd,
                        if self.store.settings.lang == "en" {
                            "Cancelled. Bookmark unchanged."
                        } else {
                            "Batal. Bookmark tidak diubah."
                        },
                    );
                }
            }
        }

        /// Baca keadaan operation unduhan hidup ke entri panel:
        /// persen/byte, jalan/jeda, dan terminal. Dipanggil
        /// tiap sync (tick 1 detik + sesudah event), nol proses
        /// atau renderer baru. Terminal (selesai, atau
        /// interrupted yang tidak bisa dilanjutkan = gagal)
        /// melepas operation-nya; entri privat/Sekali Pakai
        /// terminal tinggal hanya selama sesi privatnya
        /// hidup supaya berkas selesai bisa dibuka dan yang
        /// gagal/dibatalkan bisa dicoba lagi, lalu hilang
        /// bersama sesinya tanpa pemulihan.
        /// Interrupted yang bisa dilanjutkan adalah jeda,
        /// bukan gagal: handler selesai wry ikut terpanggil
        /// saat jeda, jadi keadaan operation ini yang
        /// menentukan, bukan event itu. Coba lagi yang
        /// unduhan barunya tidak mulai dalam 20 detik
        /// kedaluwarsa jadi label gagal memulai, entri
        /// tetap gagal/dibatalkan apa adanya.
        fn refresh_downloads(&mut self) {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
                COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS,
                COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
            };
            let en = self.store.settings.lang == "en";
            let mut retry_expired = false;
            for d in self.downloads.iter_mut() {
                if let Some(since) = d.retry_pending {
                    if since.elapsed() > Duration::from_secs(20) {
                        d.retry_pending = None;
                        retry_expired = true;
                    }
                }
            }
            if retry_expired {
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Couldn't restart the download. Check the address or connection. The old partial file was not deleted."
                    } else {
                        "Gagal memulai lagi. Periksa alamat atau koneksi. Berkas parsial lama tidak dihapus."
                    },
                );
            }
            // Entri privat/Sekali Pakai terminal yang
            // sesinya sudah ditutup hilang dari panel
            // bersama path dan URL-nya.
            let private_alive = self.tabs.iter().any(|t| t.kind == Kind::Private);
            let tab_ids: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
            self.downloads.retain(|d| {
                if d.kind == Kind::Normal || !download_terminal(&d.state) {
                    return true;
                }
                match d.kind {
                    Kind::Private => private_alive,
                    Kind::SekaliPakai => tab_ids.contains(&d.tab_id),
                    Kind::Normal => true,
                }
            });
            let ops: Vec<_> = self.download_ops.borrow().clone();
            if ops.is_empty() {
                return;
            }
            // Kecepatan/ETA hanya disampel saat panel Unduhan
            // terbuka, dari byte yang memang dibaca di sini
            // tiap tick 1 detik: nol timer/proses baru, dan
            // panel tertutup tidak membayar apa pun.
            let panel_open = self.panel == Panel::Downloads;
            let now_ms = self.started_at.elapsed().as_millis() as u64;
            let mut lepas: Vec<String> = Vec::new();
            for d in self.downloads.iter_mut() {
                if d.state != "jalan" && d.state != "jeda" {
                    continue;
                }
                let Some((key, op)) = download_op_lookup(&ops, &d.path, &d.name) else {
                    continue;
                };
                let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
                let (mut received, mut total) = (0i64, 0i64);
                let mut can = windows_core::BOOL(0);
                unsafe {
                    if op.State(&mut state).is_err() {
                        continue;
                    }
                    let _ = op.BytesReceived(&mut received);
                    let _ = op.TotalBytesToReceive(&mut total);
                    let _ = op.CanResume(&mut can);
                }
                d.received = received.max(0);
                d.total = total.max(0);
                d.can_resume = can.as_bool();
                let state_now = if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                    "selesai"
                } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                    if d.can_resume {
                        "jeda"
                    } else {
                        "gagal"
                    }
                } else {
                    "jalan"
                };
                d.state = state_now.into();
                if state_now == "selesai" {
                    // Selesai privat/Sekali Pakai tinggal
                    // selama sesinya hidup buat dibuka
                    // berkas/foldernya; pembersihan sesi di
                    // atas yang menghapusnya saat sesi
                    // ditutup.
                    d.can_resume = false;
                    lepas.push(key);
                } else if state_now == "gagal" {
                    // Gagal privat/Sekali Pakai tinggal
                    // selama sesinya hidup buat coba lagi;
                    // pembersihan sesi di atas yang
                    // menghapusnya saat sesi ditutup.
                    lepas.push(key);
                }
                if panel_open {
                    // Jeda/terminal mereset tracker di dalam
                    // observe: ETA basi tidak tampil dan lanjut
                    // sesudah jeda tidak melonjak.
                    d.speed.observe(state_now, d.received, now_ms);
                }
            }
            if !lepas.is_empty() {
                self.download_ops
                    .borrow_mut()
                    .retain(|(k, _)| !lepas.contains(k));
                // Berkas terminal sudah di disk (selesai
                // atau parsial), reservasi namanya bebas;
                // cek disk yang menjaga nama itu sesudahnya.
                self.download_reserved
                    .borrow_mut()
                    .retain(|p| !lepas.iter().any(|k| k.eq_ignore_ascii_case(p)));
            }
        }

        /// Konfirmasi hapus satu entri, batalkan satu
        /// unduhan aktif, dan bersihkan semua catatan
        /// terminal lewat beberapa detik batal sendiri
        /// sebelum panel digambar/diklik.
        fn expire_download_confirms(&mut self) {
            if let Some((_, _, _, _, _, armed_at)) = &self.download_delete_confirm {
                if !bookmark_delete_confirm_active(armed_at.elapsed().as_secs()) {
                    self.download_delete_confirm = None;
                }
            }
            if let Some((_, _, _, _, _, armed_at)) = &self.download_cancel_confirm {
                if !bookmark_delete_confirm_active(armed_at.elapsed().as_secs()) {
                    self.download_cancel_confirm = None;
                }
            }
            if let Some((_, armed_at)) = &self.download_clear_confirm {
                if !bookmark_delete_confirm_active(armed_at.elapsed().as_secs()) {
                    self.download_clear_confirm = None;
                }
            }
            if let Some((_, _, _, _, _, armed_at)) = &self.download_open_confirm {
                if !bookmark_delete_confirm_active(armed_at.elapsed().as_secs()) {
                    self.download_open_confirm = None;
                }
            }
        }

        /// Buka berkas atau folder entri selesai di posisi
        /// tampil `pos` (baris "Buka berkas"/"Buka folder"
        /// di bawah entri, dan klik baris utama selesai
        /// yang tetap membuka folder). Target dicocokkan
        /// kunci persis (nama, path, state, url) sesudah
        /// keadaan dibaca segar, jadi daftar bergeser tidak
        /// pernah membuka entri lain. Berkas diperiksa ulang
        /// saat diklik, bukan polling: harus berkas biasa
        /// anak langsung folder unduhan dan hasil kanonisnya
        /// tetap di folder itu, jadi symlink/junction yang
        /// menunjuk keluar tidak pernah dibuka. Hilang
        /// berarti toast jujur tanpa mengarang penyebab,
        /// entri ditandai hilang dan tidak dihapus otomatis,
        /// barisnya tetap bisa diklik buat memeriksa ulang.
        /// "Buka berkas" semua jenis lewat aplikasi bawaan
        /// sistem (ShellExecuteW, path satu argumen
        /// terpisah, bukan string shell), tidak pernah
        /// otomatis saat unduhan selesai dan tidak melewati
        /// peringatan keamanan Windows; jenis yang bisa
        /// menjalankan program/skrip/makro/penginstal
        /// meminta konfirmasi klik kedua di baris yang sama
        /// dulu. "Buka folder" membuka Explorer dengan
        /// berkas terpilih bila berkasnya ada; berkas hilang
        /// tapi folder ada membuka foldernya saja plus
        /// toast berkas tidak ditemukan; folder hilang
        /// gagal jujur tanpa membuka apa pun. Klik beruntun
        /// entri dan aksi yang sama dalam jendela kunci
        /// diabaikan. Nol webview/renderer/timer baru:
        /// Explorer dan aplikasi pembuka adalah proses
        /// sistem di luar Hampa. Entri privat/Sekali Pakai
        /// selesai boleh selama sesinya hidup, path hanya
        /// di memori.
        fn open_download_entry(&mut self, pos: usize, folder: bool) {
            let en = self.store.settings.lang == "en";
            self.download_delete_confirm = None;
            self.download_cancel_confirm = None;
            self.download_clear_confirm = None;
            let Some(idx) = self.downloads.len().checked_sub(1 + pos) else {
                self.download_open_confirm = None;
                return;
            };
            let d = &self.downloads[idx];
            let key = (
                d.name.clone(),
                d.path.clone(),
                d.state.clone(),
                d.url.clone(),
            );
            let armed = !folder
                && matches!(
                    &self.download_open_confirm,
                    Some((i, n, p, st, u, _))
                        if *i == idx && *n == key.0 && *p == key.1
                            && *st == key.2 && *u == key.3
                );
            if folder {
                self.download_open_confirm = None;
            }
            // Keadaan dibaca segar dulu; entri yang berubah
            // state atau hilang tidak pernah dibuka.
            self.refresh_downloads();
            let entries: Vec<(&str, &str, &str, &str)> = self
                .downloads
                .iter()
                .map(|d| {
                    (
                        d.name.as_str(),
                        d.path.as_str(),
                        d.state.as_str(),
                        d.url.as_str(),
                    )
                })
                .collect();
            let Some(at) =
                download_open_target(&entries, idx, (&key.0, &key.1, &key.2, &key.3))
            else {
                self.download_open_confirm = None;
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Download entry changed or not found. Nothing was opened."
                    } else {
                        "Entri unduhan berubah atau tidak ditemukan. Tidak ada yang dibuka."
                    },
                );
                return;
            };
            let (name, path) = (
                self.downloads[at].name.clone(),
                self.downloads[at].path.clone(),
            );
            // Satu klik satu pembukaan: klik beruntun entri
            // dan aksi yang sama dalam jendela kunci
            // diabaikan diam-diam, yang pertama sudah jalan.
            if let Some((n, p, f, since)) = &self.download_open_lock {
                if *n == name
                    && *p == path
                    && *f == folder
                    && download_open_lock_active(since.elapsed().as_millis() as u64)
                {
                    return;
                }
            }
            let dir = downloads_dir();
            let file_present = download_parent_is(&path, &dir.to_string_lossy())
                && std::path::Path::new(&path).is_file()
                && match (
                    std::fs::canonicalize(&path),
                    std::fs::canonicalize(&dir),
                ) {
                    (Ok(file), Ok(folder_path)) => {
                        file.parent() == Some(folder_path.as_path())
                    }
                    _ => false,
                };
            if folder {
                match download_open_folder_decision(
                    &self.downloads[at].state,
                    file_present,
                    dir.is_dir(),
                ) {
                    DownloadOpenFolder::SelectFile => {
                        let dibuka = std::process::Command::new("explorer.exe")
                            .arg(download_explorer_select_arg(&path))
                            .spawn()
                            .is_ok();
                        self.downloads[at].missing = false;
                        if dibuka {
                            self.download_open_lock =
                                Some((name, path, true, Instant::now()));
                        } else {
                            native::show_toast(
                                self.hwnd,
                                if en {
                                    "The folder could not be opened."
                                } else {
                                    "Folder tidak bisa dibuka."
                                },
                            );
                        }
                    }
                    DownloadOpenFolder::FolderOnly => {
                        self.downloads[at].missing = true;
                        let dibuka = std::process::Command::new("explorer.exe")
                            .arg(&dir)
                            .spawn()
                            .is_ok();
                        if dibuka {
                            self.download_open_lock =
                                Some((name, path, true, Instant::now()));
                        }
                        native::show_toast(self.hwnd, download_missing_file_label(en));
                    }
                    DownloadOpenFolder::FolderMissing => {
                        self.downloads[at].missing = true;
                        native::show_toast(
                            self.hwnd,
                            download_missing_folder_label(en),
                        );
                    }
                    DownloadOpenFolder::Nothing => {}
                }
                return;
            }
            match download_open_file_decision(
                &self.downloads[at].state,
                file_present,
                download_file_risky(&name),
                armed,
            ) {
                DownloadOpenFile::Missing => {
                    self.download_open_confirm = None;
                    self.downloads[at].missing = true;
                    native::show_toast(self.hwnd, download_missing_file_label(en));
                }
                DownloadOpenFile::ConfirmRisky => {
                    self.downloads[at].missing = false;
                    self.download_open_confirm =
                        Some((at, key.0, key.1, key.2, key.3, Instant::now()));
                }
                DownloadOpenFile::Open => {
                    self.download_open_confirm = None;
                    self.downloads[at].missing = false;
                    // Aplikasi bawaan sistem lewat
                    // ShellExecuteW: path satu argumen
                    // terpisah, tanpa string shell, dan
                    // peringatan keamanan Windows tetap
                    // tampil apa adanya.
                    use std::os::windows::ffi::OsStrExt;
                    let verb: Vec<u16> =
                        std::ffi::OsStr::new("open").encode_wide().chain([0]).collect();
                    let file: Vec<u16> = std::ffi::OsStr::new(&path)
                        .encode_wide()
                        .chain([0])
                        .collect();
                    let dir_w: Vec<u16> =
                        dir.as_os_str().encode_wide().chain([0]).collect();
                    let result = unsafe {
                        windows_sys::Win32::UI::Shell::ShellExecuteW(
                            self.hwnd as windows_sys::Win32::Foundation::HWND,
                            verb.as_ptr(),
                            file.as_ptr(),
                            std::ptr::null(),
                            dir_w.as_ptr(),
                            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                        )
                    };
                    if result as usize > 32 {
                        self.download_open_lock =
                            Some((name, path, false, Instant::now()));
                    } else {
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "The file was found, but it could not be opened."
                            } else {
                                "Berkas ditemukan, tetapi tidak bisa dibuka."
                            },
                        );
                    }
                }
                DownloadOpenFile::Nothing => {}
            }
        }

        /// Klik baris panel Unduhan: baris utama jalan
        /// dijeda, jeda yang bisa dilanjutkan dilanjutkan,
        /// selesai membuka foldernya dengan berkas terpilih
        /// tanpa menjalankan berkas, gagal/dibatalkan tidak
        /// membuka apa pun. Baris "Buka berkas" lalu "Buka
        /// folder" di bawah entri selesai (sebelum baris
        /// hapus) membuka berkasnya lewat aplikasi bawaan
        /// sistem atau foldernya di Explorer, lewat
        /// open_download_entry. Baris "Batalkan unduhan" di
        /// bawah entri aktif (berjalan/jeda) membatalkan
        /// tepat entri itu dua klik pola hapus bookmark:
        /// klik pertama mempersenjatai konfirmasi di baris
        /// sama menyebut nama berkas dan berkas parsial
        /// mungkin tertinggal, klik kedua dalam beberapa
        /// detik memanggil Cancel() operation-nya dan
        /// entri jadi "dibatalkan" terminal yang boleh
        /// dihapus/dibersihkan seperti selesai/gagal,
        /// berkas di disk tidak dihapus oleh hapus entri
        /// dan tidak diklaim terhapus oleh batal. Target
        /// dicocokkan kunci persis (nama, path, state, url)
        /// seperti hapus entri sesudah keadaan dibaca
        /// segar, jadi daftar bergeser atau entri yang
        /// baru selesai tidak pernah membatalkan entri
        /// lain. Operation yang sudah dilepas lewat batas
        /// 32 jujur tidak bisa dibatalkan dari panel dan
        /// state-nya tidak diubah seolah batal. Entri
        /// privat/Sekali Pakai terminal tinggal selama
        /// sesinya hidup (selesai buat dibuka, dibatalkan
        /// buat coba lagi). Baris "Coba lagi"
        /// di bawah entri gagal/dibatalkan (sebelum baris
        /// hapus) memulai unduhan baru dari URL tersimpan
        /// entri itu lewat tab sejenis sesi yang sudah ada,
        /// satu klik, kunci klik dobel per entri, hanya
        /// http/https, alamat sama yang sedang berjalan
        /// tidak diunduh ganda; entri lama diganti di
        /// tempat saat unduhan barunya mulai, nama berkas
        /// tidak pernah menimpa berkas selesai/parsial,
        /// dan parsial lama tidak dihapus otomatis. Baris
        /// "Hapus dari daftar" di bawah entri terminal
        /// (selesai/gagal/dibatalkan) menghapus satu entri
        /// itu dari daftar saja dua klik yang sama, berkas
        /// di disk tetap ada dan operation tidak disentuh.
        /// Berjalan/jeda tidak punya baris hapus, jadi
        /// hapus entri tidak pernah jadi pembatalan
        /// terselubung. Baris "Bersihkan yang selesai,
        /// gagal, dan dibatalkan" di atas daftar (hanya
        /// tampil bila ada entri terminal) pola dua klik
        /// yang sama: klik pertama mempersenjatai
        /// konfirmasi menyebut jumlah persis snapshot
        /// entri terminal saat itu, klik kedua
        /// membersihkan tepat snapshot itu dari daftar
        /// saja; entri yang baru terminal sesudahnya tetap
        /// tampil, berjalan/jeda dan berkas di disk tidak
        /// disentuh, folder tidak dibuka. Klik baris lain
        /// membatalkan konfirmasi yang sedang
        /// dipersenjatai.
        fn click_download(&mut self, row: usize) {
            self.expire_download_confirms();
            let states: Vec<&str> = self
                .downloads
                .iter()
                .rev()
                .map(|d| d.state.as_str())
                .collect();
            let Some(kind) = download_panel_row(row, &states) else {
                self.download_delete_confirm = None;
                self.download_cancel_confirm = None;
                self.download_clear_confirm = None;
                self.download_open_confirm = None;
                return;
            };
            let row = match kind {
                DownloadPanelRow::Clear => {
                    let en = self.store.settings.lang == "en";
                    self.download_delete_confirm = None;
                    self.download_cancel_confirm = None;
                    self.download_open_confirm = None;
                    // Keadaan dibaca segar dulu: snapshot
                    // klik pertama dan cek ulang klik kedua
                    // sama-sama dari state operation terkini,
                    // entri privat terminal yang baru hilang
                    // tidak pernah ikut terhitung.
                    self.refresh_downloads();
                    if let Some((snapshot, _)) = self.download_clear_confirm.take() {
                        let entries: Vec<(&str, &str, &str, &str)> = self
                            .downloads
                            .iter()
                            .map(|d| {
                                (
                                    d.name.as_str(),
                                    d.path.as_str(),
                                    d.state.as_str(),
                                    d.url.as_str(),
                                )
                            })
                            .collect();
                        let keys: Vec<(&str, &str, &str, &str)> = snapshot
                            .iter()
                            .map(|(n, p, st, u)| {
                                (n.as_str(), p.as_str(), st.as_str(), u.as_str())
                            })
                            .collect();
                        let targets = download_clear_targets(&entries, &keys);
                        let n = targets.len();
                        for at in targets.into_iter().rev() {
                            self.downloads.remove(at);
                        }
                        // Panel tetap terbuka; sisa berjalan/
                        // jeda tampil urutan sama atau keadaan
                        // kosong yang sudah ada.
                        native::show_toast(
                            self.hwnd,
                            &if n == 0 {
                                if en {
                                    "Nothing was cleared. The list had already changed."
                                        .to_string()
                                } else {
                                    "Tidak ada yang dibersihkan. Daftar sudah berubah."
                                        .to_string()
                                }
                            } else if en {
                                format!(
                                    "{n} download records cleared from the list. Files are still there."
                                )
                            } else {
                                format!(
                                    "{n} catatan unduhan dibersihkan dari daftar. Berkas tetap ada."
                                )
                            },
                        );
                    } else {
                        let entries: Vec<(&str, &str, &str, &str)> = self
                            .downloads
                            .iter()
                            .map(|d| {
                                (
                                    d.name.as_str(),
                                    d.path.as_str(),
                                    d.state.as_str(),
                                    d.url.as_str(),
                                )
                            })
                            .collect();
                        let snapshot: Vec<(String, String, String, String)> =
                            download_clear_snapshot(&entries)
                                .into_iter()
                                .map(|(n, p, st, u)| {
                                    (n.into(), p.into(), st.into(), u.into())
                                })
                                .collect();
                        // Tanpa entri terminal tidak ada
                        // konfirmasi kosong yang dipersenjatai.
                        if !snapshot.is_empty() {
                            self.download_clear_confirm =
                                Some((snapshot, Instant::now()));
                        }
                    }
                    return;
                }
                DownloadPanelRow::Main(pos) => {
                    self.download_delete_confirm = None;
                    self.download_cancel_confirm = None;
                    self.download_clear_confirm = None;
                    self.download_open_confirm = None;
                    // Baris utama selesai tetap membuka
                    // foldernya seperti sebelumnya, lewat
                    // jalur yang sama dengan baris "Buka
                    // folder" di bawahnya.
                    if self
                        .downloads
                        .len()
                        .checked_sub(1 + pos)
                        .is_some_and(|idx| {
                            download_openable(&self.downloads[idx].state)
                        })
                    {
                        self.open_download_entry(pos, true);
                        return;
                    }
                    pos
                }
                DownloadPanelRow::OpenFile(pos) => {
                    self.open_download_entry(pos, false);
                    return;
                }
                DownloadPanelRow::OpenFolder(pos) => {
                    self.open_download_entry(pos, true);
                    return;
                }
                DownloadPanelRow::Cancel(pos) => {
                    let en = self.store.settings.lang == "en";
                    self.download_delete_confirm = None;
                    self.download_clear_confirm = None;
                    self.download_open_confirm = None;
                    let Some(idx) = self.downloads.len().checked_sub(1 + pos) else {
                        self.download_cancel_confirm = None;
                        return;
                    };
                    let d = &self.downloads[idx];
                    let key = (
                        d.name.clone(),
                        d.path.clone(),
                        d.state.clone(),
                        d.url.clone(),
                    );
                    let armed = matches!(
                        &self.download_cancel_confirm,
                        Some((i, n, p, st, u, _))
                            if *i == idx && *n == key.0 && *p == key.1
                                && *st == key.2 && *u == key.3
                    );
                    // Keadaan dibaca segar dulu di kedua
                    // klik: entri yang baru selesai/gagal
                    // atau berubah state tidak pernah
                    // dibatalkan, dan target dicocokkan
                    // kunci persisnya, bukan posisi tampil.
                    self.refresh_downloads();
                    let entries: Vec<(&str, &str, &str, &str)> = self
                        .downloads
                        .iter()
                        .map(|d| {
                            (
                                d.name.as_str(),
                                d.path.as_str(),
                                d.state.as_str(),
                                d.url.as_str(),
                            )
                        })
                        .collect();
                    let Some(at) = download_cancel_target(
                        &entries,
                        idx,
                        (&key.0, &key.1, &key.2, &key.3),
                    ) else {
                        self.download_cancel_confirm = None;
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "Download entry changed or not found. Nothing was cancelled."
                            } else {
                                "Entri unduhan berubah atau tidak ditemukan. Tidak ada yang dibatalkan."
                            },
                        );
                        return;
                    };
                    let (name, path) = (
                        self.downloads[at].name.clone(),
                        self.downloads[at].path.clone(),
                    );
                    let ops: Vec<_> = self.download_ops.borrow().clone();
                    let Some((op_key, op)) = download_op_lookup(&ops, &path, &name)
                    else {
                        // Operation sudah dilepas lewat
                        // batas 32 (atau tidak teridentifikasi
                        // persis): jujur tidak bisa dibatalkan
                        // dari panel, state tidak diubah
                        // seolah batal.
                        self.download_cancel_confirm = None;
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "This download cannot be cancelled from this panel. Its operation was already released."
                            } else {
                                "Unduhan ini tidak bisa dibatalkan dari panel. Operation-nya sudah dilepas."
                            },
                        );
                        return;
                    };
                    if !armed {
                        self.download_cancel_confirm =
                            Some((at, key.0, key.1, key.2, key.3, Instant::now()));
                        return;
                    }
                    self.download_cancel_confirm = None;
                    if unsafe { op.Cancel().is_err() } {
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "Cancelling failed. The download was not marked cancelled."
                            } else {
                                "Membatalkan gagal. Unduhan tidak ditandai dibatalkan."
                            },
                        );
                        return;
                    }
                    // Balapan detik terakhir: unduhan yang
                    // ternyata sudah selesai berakhir
                    // selesai, bukan dibatalkan.
                    use webview2_com::Microsoft::Web::WebView2::Win32::{
                        COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
                        COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS,
                    };
                    let mut op_state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
                    let selesai = unsafe {
                        op.State(&mut op_state).is_ok()
                            && op_state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED
                    };
                    self.download_ops
                        .borrow_mut()
                        .retain(|(k, _)| k != &op_key);
                    // Terminal privat/Sekali Pakai tinggal
                    // selama sesinya hidup: selesai buat
                    // dibuka, dibatalkan buat coba lagi.
                    self.downloads[at].state = if selesai {
                        "selesai".into()
                    } else {
                        "dibatalkan".into()
                    };
                    self.downloads[at].can_resume = false;
                    self.downloads[at].missing = false;
                    native::show_toast(
                        self.hwnd,
                        if selesai {
                            if en {
                                "The download had already finished. Nothing was cancelled."
                            } else {
                                "Unduhan sudah selesai. Tidak ada yang dibatalkan."
                            }
                        } else if en {
                            "Download cancelled. A partial file may remain."
                        } else {
                            "Unduhan dibatalkan. Berkas parsial mungkin tertinggal."
                        },
                    );
                    return;
                }
                DownloadPanelRow::Retry(pos) => {
                    let en = self.store.settings.lang == "en";
                    self.download_delete_confirm = None;
                    self.download_cancel_confirm = None;
                    self.download_clear_confirm = None;
                    self.download_open_confirm = None;
                    let Some(idx) = self.downloads.len().checked_sub(1 + pos) else {
                        return;
                    };
                    let d = &self.downloads[idx];
                    let key = (
                        d.name.clone(),
                        d.path.clone(),
                        d.state.clone(),
                        d.url.clone(),
                    );
                    // Keadaan dibaca segar dulu; target
                    // dicocokkan kunci persisnya seperti
                    // batalkan/hapus, daftar bergeser tidak
                    // pernah mencoba lagi entri lain.
                    self.refresh_downloads();
                    let entries: Vec<(&str, &str, &str, &str)> = self
                        .downloads
                        .iter()
                        .map(|d| {
                            (
                                d.name.as_str(),
                                d.path.as_str(),
                                d.state.as_str(),
                                d.url.as_str(),
                            )
                        })
                        .collect();
                    let Some(at) = download_retry_target(
                        &entries,
                        idx,
                        (&key.0, &key.1, &key.2, &key.3),
                    ) else {
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "Download entry changed or not found. Nothing was started."
                            } else {
                                "Entri unduhan berubah atau tidak ditemukan. Tidak ada yang dimulai."
                            },
                        );
                        return;
                    };
                    // Klik dobel selama unduhan baru belum
                    // mulai diabaikan: satu klik satu
                    // unduhan baru, tanpa retry otomatis.
                    if self.downloads[at].retry_pending.is_some() {
                        return;
                    }
                    let (url, kind, tab_id) = (
                        self.downloads[at].url.clone(),
                        self.downloads[at].kind,
                        self.downloads[at].tab_id,
                    );
                    if !download_retry_url_ok(&url) {
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "This address can't be retried."
                            } else {
                                "Alamat tidak bisa dicoba lagi."
                            },
                        );
                        return;
                    }
                    // Alamat sama yang sedang berjalan/jeda
                    // tidak diunduh ganda dari entri lain.
                    if self.downloads.iter().enumerate().any(|(i, d)| {
                        i != at
                            && d.url == url
                            && download_cancelable(&d.state)
                    }) {
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "A download from the same address is already running."
                            } else {
                                "Unduhan dari alamat yang sama sedang berjalan."
                            },
                        );
                        return;
                    }
                    // Unduhan baru dimulai dari tab yang
                    // sudah ada dan sejenis sesi: Sekali
                    // Pakai tab persis asalnya, privat tab
                    // privat yang hidup, normal tab normal
                    // yang hidup. Tab tidur tidak
                    // dibangunkan dan tab baru tidak dibuat,
                    // jadi nol renderer/proses baru selain
                    // unduhan itu sendiri; sesi lain tidak
                    // pernah dipakai supaya URL dan cookie
                    // tidak bocor antar sesi.
                    let tab_at = match kind {
                        Kind::SekaliPakai => self
                            .tabs
                            .iter()
                            .position(|t| t.id == tab_id && t.view.is_some()),
                        Kind::Private | Kind::Normal => {
                            let active_ok = self
                                .tabs
                                .get(self.active)
                                .is_some_and(|t| {
                                    t.kind == kind && t.view.is_some()
                                });
                            if active_ok {
                                Some(self.active)
                            } else {
                                self.tabs
                                    .iter()
                                    .position(|t| {
                                        t.id == tab_id && t.view.is_some()
                                    })
                                    .or_else(|| {
                                        self.tabs.iter().position(|t| {
                                            t.kind == kind && t.view.is_some()
                                        })
                                    })
                            }
                        }
                    };
                    let Some(tab_at) = tab_at else {
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "Couldn't start the download. Check your connection and try again."
                            } else {
                                "Gagal memulai unduhan. Periksa koneksi lalu coba lagi."
                            },
                        );
                        return;
                    };
                    // Host tidak punya API mulai unduhan
                    // langsung, jadi tautan unduhan diklik
                    // di halaman tab itu sendiri: respons
                    // lampiran dan tautan unduhan seasal
                    // mulai mengunduh tanpa navigasi.
                    let url_json = serde_json::to_string(&url)
                        .unwrap_or_else(|_| "\"\"".into());
                    let script = format!(
                        "(()=>{{const a=document.createElement('a');a.href={url_json};a.download='';a.rel='noopener';(document.body||document.documentElement).appendChild(a);a.click();a.remove();}})()"
                    );
                    let started = self
                        .tabs
                        .get(tab_at)
                        .and_then(|t| t.view.as_ref())
                        .map(|view| view.evaluate_script(&script).is_ok())
                        .unwrap_or(false);
                    if !started {
                        native::show_toast(
                            self.hwnd,
                            if en {
                                "Couldn't start the download. Check your connection and try again."
                            } else {
                                "Gagal memulai unduhan. Periksa koneksi lalu coba lagi."
                            },
                        );
                        return;
                    }
                    // Entri lama diganti di tempat saat
                    // unduhan barunya benar-benar mulai
                    // (DownloadStarted), posisi baris dan
                    // gulir panel tidak berubah; sampai
                    // itu barisnya "Menyiapkan coba lagi".
                    self.downloads[at].retry_pending = Some(Instant::now());
                    return;
                }
                DownloadPanelRow::Delete(pos) => {
                    let en = self.store.settings.lang == "en";
                    self.download_cancel_confirm = None;
                    self.download_clear_confirm = None;
                    self.download_open_confirm = None;
                    let Some(idx) = self.downloads.len().checked_sub(1 + pos) else {
                        self.download_delete_confirm = None;
                        return;
                    };
                    let d = &self.downloads[idx];
                    let key = (
                        d.name.clone(),
                        d.path.clone(),
                        d.state.clone(),
                        d.url.clone(),
                    );
                    let armed = matches!(
                        &self.download_delete_confirm,
                        Some((i, n, p, st, u, _))
                            if *i == idx && *n == key.0 && *p == key.1
                                && *st == key.2 && *u == key.3
                    );
                    if armed {
                        self.download_delete_confirm = None;
                        let entries: Vec<(&str, &str, &str, &str)> = self
                            .downloads
                            .iter()
                            .map(|d| {
                                (
                                    d.name.as_str(),
                                    d.path.as_str(),
                                    d.state.as_str(),
                                    d.url.as_str(),
                                )
                            })
                            .collect();
                        let target = download_delete_target(
                            &entries,
                            idx,
                            (&key.0, &key.1, &key.2, &key.3),
                        );
                        match target {
                            Some(at) => {
                                self.downloads.remove(at);
                                native::show_toast(
                                    self.hwnd,
                                    if en {
                                        "Entry removed from the list. The file is still there."
                                    } else {
                                        "Entri dihapus dari daftar. Berkas tetap ada."
                                    },
                                );
                            }
                            None => {
                                // Target hilang/berubah: tidak
                                // menghapus entri lain, daftar
                                // disegarkan render berikutnya.
                                native::show_toast(
                                    self.hwnd,
                                    if en {
                                        "Download entry not found. Nothing was changed."
                                    } else {
                                        "Entri unduhan tidak ditemukan. Tidak ada yang diubah."
                                    },
                                );
                            }
                        }
                    } else {
                        self.download_delete_confirm =
                            Some((idx, key.0, key.1, key.2, key.3, Instant::now()));
                    }
                    return;
                }
            };
            let Some(idx) = self.downloads.len().checked_sub(1 + row) else {
                return;
            };
            let (path, name) = (
                self.downloads[idx].path.clone(),
                self.downloads[idx].name.clone(),
            );
            // Keadaan dibaca segar dulu; entri privat yang
            // baru terminal sudah terhapus dan kliknya diam.
            self.refresh_downloads();
            let Some(idx) = self
                .downloads
                .iter()
                .rposition(|d| d.path == path && d.name == name)
            else {
                return;
            };
            let ops: Vec<_> = self.download_ops.borrow().clone();
            let found = download_op_lookup(&ops, &path, &name);
            let can_resume = match &found {
                Some((_, op)) => {
                    let mut can = windows_core::BOOL(0);
                    unsafe { op.CanResume(&mut can).is_ok() && can.as_bool() }
                }
                None => self.downloads[idx].can_resume,
            };
            match download_click_action(&self.downloads[idx].state, can_resume) {
                DownloadClick::Pause => {
                    if let Some((_, op)) = found {
                        unsafe {
                            let _ = op.Pause();
                        }
                    }
                }
                DownloadClick::Resume => {
                    if let Some((_, op)) = found {
                        unsafe {
                            let _ = op.Resume();
                        }
                    }
                }
                DownloadClick::OpenFolder => {
                    // Selesai sudah dialihkan ke
                    // open_download_entry di cabang Main di
                    // atas sebelum keadaan dibaca segar;
                    // cabang ini hanya jaga-jaga dan tidak
                    // membuka apa pun dari posisi yang
                    // mungkin sudah bergeser.
                }
                DownloadClick::Nothing => {}
            }
        }

        fn panel_rows(&mut self) -> (String, Vec<(String, String)>) {
            let en = self.store.settings.lang == "en";
            // Permukaan baca panel ikut penjaga homograf
            // IDN dan sakelar selalu-punycode profil ini;
            // URL tersimpan tetap kanonis xn--.
            let always_punycode = self.store.settings.always_punycode;
            match self.panel {
                Panel::Bookmarks => {
                    // Baris "Cari bookmark" dan "Urutkan
                    // bookmark" di atas daftar, lima pilihan
                    // urutan + keterangan selama pilihan
                    // dibuka, baris "Hapus saringan" selama
                    // saringan aktif, lalu tiga baris per
                    // hasil (buka, Edit, lalu "Hapus
                    // bookmark"; baris hapus yang
                    // dipersenjatai jadi "Hapus bookmark
                    // ini?" plus keterangan riwayat/cookie/
                    // cache tidak ikut). Saringan dan
                    // urutan tampilan
                    // hanya bookmark profil aktif di memori:
                    // urutan tersimpan tidak berubah, hasil
                    // saringan yang sama hanya ditampilkan
                    // menurut pilihan urutan profil ini, dan
                    // peta posisi hasil ke indeks asli +
                    // pasangan judul/alamat disimpan buat
                    // klik render ini. Judul panel jadi petunjuk editor/
                    // kolom cari selama salah satunya jalan:
                    // tahap, Enter, dan Esc selalu terlihat,
                    // bukan cuma toast sesaat.
                    let plain = |t: &str| t.replace('&', "&&");
                    let title = match (self.bookmark_edit.as_ref().map(|e| e.stage), en) {
                        (Some(BookmarkEditStage::Title), true) => {
                            "Editing bookmark title \u{b7} Enter for address \u{b7} Esc Cancel".into()
                        }
                        (Some(BookmarkEditStage::Title), false) => {
                            "Mengedit judul bookmark \u{b7} Enter lanjut alamat \u{b7} Esc Batal".into()
                        }
                        (Some(BookmarkEditStage::Url), true) => {
                            "Editing bookmark address \u{b7} Enter Save \u{b7} Esc Cancel".into()
                        }
                        (Some(BookmarkEditStage::Url), false) => {
                            "Mengedit alamat bookmark \u{b7} Enter Simpan \u{b7} Esc Batal".into()
                        }
                        (None, true) if self.bookmark_search_active => {
                            "Search bookmarks \u{b7} Type a bookmark title or address \u{b7} Enter Done \u{b7} Esc Clear filter".into()
                        }
                        (None, false) if self.bookmark_search_active => {
                            "Cari bookmark \u{b7} Ketik judul atau alamat bookmark \u{b7} Enter Selesai \u{b7} Esc Hapus saringan".into()
                        }
                        (None, true) => "Bookmarks".into(),
                        (None, false) => "Bookmark".into(),
                    };
                    let refs: Vec<(&str, &str)> = self
                        .store
                        .bookmarks
                        .iter()
                        .map(|b| (b.title.as_str(), b.url.as_str()))
                        .collect();
                    let mut matched = sort_bookmark_indices(
                        &refs,
                        filter_bookmarks(&refs, &self.bookmark_search_query),
                        self.store.settings.bookmark_sort,
                    );
                    // Selama saringan aktif, entri yang
                    // hanya cocok lewat nama pengguna
                    // mirip domain tepercaya tampil di
                    // bawah kecocokan host asli (uzume);
                    // partisi stabil, jadi urutan pilihan
                    // pengguna tetap berlaku di dalam
                    // tiap kelompok.
                    if !self.bookmark_search_query.trim().is_empty() {
                        let (mut utama, mut turun): (Vec<usize>, Vec<usize>) =
                            (Vec::new(), Vec::new());
                        for i in matched {
                            let b = &self.store.bookmarks[i];
                            if deceptive_username_only_match(
                                &b.title,
                                &b.url,
                                &self.bookmark_search_query,
                            ) {
                                turun.push(i);
                            } else {
                                utama.push(i);
                            }
                        }
                        utama.extend(turun);
                        matched = utama;
                    }
                    self.bookmark_search_indices = matched.clone();
                    self.bookmark_search_keys = matched
                        .iter()
                        .map(|i| {
                            let b = &self.store.bookmarks[*i];
                            (b.title.clone(), b.url.clone())
                        })
                        .collect();
                    let total = self.store.bookmarks.len();
                    let count = if en {
                        format!("{} of {total} bookmarks", matched.len())
                    } else {
                        format!("{} dari {total} bookmark", matched.len())
                    };
                    let filter_active = !self.bookmark_search_query.trim().is_empty();
                    let mut rows: Vec<(String, String)> = Vec::new();
                    rows.push((
                        if en { "Search bookmarks".into() } else { "Cari bookmark".into() },
                        if filter_active {
                            format!(
                                "\u{201c}{}\u{201d} \u{b7} {count}",
                                plain(self.bookmark_search_query.trim())
                            )
                        } else if en {
                            format!("Type a bookmark title or address \u{b7} {count}")
                        } else {
                            format!("Ketik judul atau alamat bookmark \u{b7} {count}")
                        },
                    ));
                    let sort_note = if en {
                        "Display order only. Your stored bookmark order does not change."
                    } else {
                        "Urutan tampilan saja. Urutan bookmark tersimpan tidak berubah."
                    };
                    rows.push((
                        if en {
                            "Sort bookmarks".into()
                        } else {
                            "Urutkan bookmark".into()
                        },
                        format!(
                            "{} \u{b7} {sort_note}",
                            self.store.settings.bookmark_sort.label(en)
                        ),
                    ));
                    if self.bookmark_sort_open {
                        for sort in BookmarkSort::ALL {
                            let active = sort == self.store.settings.bookmark_sort;
                            rows.push((
                                format!(
                                    "{} {}",
                                    if active { "\u{25cf}" } else { "\u{25cb}" },
                                    sort.label(en)
                                ),
                                if active {
                                    if en {
                                        "Active choice".into()
                                    } else {
                                        "Pilihan aktif".into()
                                    }
                                } else if en {
                                    "Click to use".into()
                                } else {
                                    "Klik buat memakai".into()
                                },
                            ));
                        }
                        rows.push((
                            sort_note.into(),
                            if en {
                                "Export keeps the stored order".into()
                            } else {
                                "Ekspor tetap urutan tersimpan".into()
                            },
                        ));
                    }
                    if filter_active {
                        rows.push((
                            if en { "Clear filter".into() } else { "Hapus saringan".into() },
                            count.clone(),
                        ));
                    }
                    if matched.is_empty() {
                        rows.push(if total == 0 {
                            (
                                if en {
                                    "No bookmarks yet".into()
                                } else {
                                    "Belum ada bookmark".into()
                                },
                                if en {
                                    "Press Ctrl+D on a page to bookmark it".into()
                                } else {
                                    "Tekan Ctrl+D di halaman buat mem-bookmark".into()
                                },
                            )
                        } else {
                            (
                                if en {
                                    "No matching bookmarks".into()
                                } else {
                                    "Tidak ada bookmark yang cocok".into()
                                },
                                count,
                            )
                        });
                    }
                    for i in &matched {
                        let b = &self.store.bookmarks[*i];
                        rows.push((plain(&b.title), plain(&panel_address_label(&b.url, always_punycode, en))));
                        rows.push(("Edit".into(), plain(&b.title)));
                        let armed = matches!(
                            &self.bookmark_delete_confirm,
                            Some((index, title, url, _))
                                if *index == *i && *title == b.title && *url == b.url
                        );
                        rows.push(if armed {
                            (
                                if en {
                                    "Delete this bookmark?".into()
                                } else {
                                    "Hapus bookmark ini?".into()
                                },
                                if en {
                                    "Only this bookmark will be deleted. History, cookies, and cache will not be deleted."
                                        .into()
                                } else {
                                    "Hanya bookmark ini yang dihapus. Riwayat, cookie, dan cache tidak ikut terhapus."
                                        .into()
                                },
                            )
                        } else {
                            (
                                if en {
                                    "Delete bookmark".into()
                                } else {
                                    "Hapus bookmark".into()
                                },
                                plain(&b.title),
                            )
                        });
                    }
                    (title, rows)
                }
                Panel::History => {
                    // Baris "Cari riwayat" di atas daftar,
                    // baris "Hapus saringan" selama
                    // saringan aktif, lalu hasil kronologis
                    // terbaru dulu, dua baris per hasil
                    // (buka, lalu "Hapus entri ini"; baris
                    // hapus yang dipersenjatai jadi label
                    // konfirmasi klik lagi + keterangan
                    // cookie/cache/bookmark tidak ikut).
                    // Saringan hanya riwayat profil aktif
                    // di memori (privat/sekali pakai tidak
                    // pernah masuk riwayat): urutan dan
                    // isi tersimpan tidak berubah, hasil
                    // tersaring ditampilkan maks 200
                    // terbaru dengan hitungan jujur, tanpa
                    // saringan daftar penuh. Tanpa saringan
                    // dan riwayat tidak kosong, sesudah
                    // baris cari ada bagian "Lanjut baca":
                    // maks lima halaman berbeda terakhir
                    // (dedupe alamat persis, terbaru dulu)
                    // dari riwayat profil aktif yang sama,
                    // klik membuka halamannya. Riwayat
                    // kosong tidak menampilkan bagian itu
                    // sama sekali, saringan aktif juga
                    // menyembunyikannya supaya hasil tidak
                    // tercampur. Peta posisi hasil dan
                    // Lanjut baca ke indeks asli + tigaan
                    // judul/alamat/waktu disimpan buat klik
                    // render ini. Judul kosong tampil
                    // host+path alamatnya. Nol renderer/
                    // proses/fetch baru, tanpa shortcut
                    // baru: semua dari riwayat di memori.
                    let plain = |t: &str| t.replace('&', "&&");
                    let title = match (self.history_search_active, en) {
                        (true, true) => {
                            "Search history \u{b7} Type a history title or address \u{b7} Enter Done \u{b7} Esc Clear filter".into()
                        }
                        (true, false) => {
                            "Cari riwayat \u{b7} Ketik judul atau alamat riwayat \u{b7} Enter Selesai \u{b7} Esc Hapus saringan".into()
                        }
                        (false, true) => "History".into(),
                        (false, false) => "Riwayat".into(),
                    };
                    let refs: Vec<(&str, &str)> = self
                        .store
                        .history
                        .iter()
                        .map(|x| (x.title.as_str(), x.url.as_str()))
                        .collect();
                    let hasil = filter_history(&refs, &self.history_search_query);
                    self.history_search_indices = hasil.indices.clone();
                    self.history_search_keys = hasil
                        .indices
                        .iter()
                        .map(|i| {
                            let x = &self.store.history[*i];
                            (x.title.clone(), x.url.clone(), x.at_unix)
                        })
                        .collect();
                    let filter_active = !self.history_search_query.trim().is_empty();
                    // Bagian Lanjut baca hanya tanpa
                    // saringan; riwayat kosong menghasilkan
                    // daftar kosong dan bagiannya tidak
                    // ditampilkan.
                    self.history_continue_indices = if filter_active {
                        Vec::new()
                    } else {
                        continue_reading_indices(&refs)
                    };
                    self.history_continue_keys = self
                        .history_continue_indices
                        .iter()
                        .map(|i| {
                            let x = &self.store.history[*i];
                            (x.title.clone(), x.url.clone(), x.at_unix)
                        })
                        .collect();
                    let count = if filter_active && hasil.total > hasil.indices.len() {
                        if en {
                            format!(
                                "{} of {} match, narrow your keywords",
                                format_grouped_count(hasil.indices.len(), en),
                                format_grouped_count(hasil.total, en)
                            )
                        } else {
                            format!(
                                "{} dari {} cocok, persempit kata kunci",
                                format_grouped_count(hasil.indices.len(), en),
                                format_grouped_count(hasil.total, en)
                            )
                        }
                    } else if en {
                        format!(
                            "{} {}",
                            format_grouped_count(hasil.total, en),
                            if hasil.total == 1 { "result" } else { "results" }
                        )
                    } else {
                        format!("{} hasil", format_grouped_count(hasil.total, en))
                    };
                    let mut rows: Vec<(String, String)> = Vec::new();
                    rows.push((
                        if en { "Search history".into() } else { "Cari riwayat".into() },
                        if filter_active {
                            format!(
                                "\u{201c}{}\u{201d} \u{b7} {count}",
                                plain(self.history_search_query.trim())
                            )
                        } else if en {
                            format!("Type a history title or address \u{b7} {count}")
                        } else {
                            format!("Ketik judul atau alamat riwayat \u{b7} {count}")
                        },
                    ));
                    if filter_active {
                        rows.push((
                            if en { "Clear filter".into() } else { "Hapus saringan".into() },
                            count.clone(),
                        ));
                    }
                    if !self.history_continue_indices.is_empty() {
                        let n = self.history_continue_indices.len();
                        rows.push((
                            if en {
                                "Continue reading".into()
                            } else {
                                "Lanjut baca".into()
                            },
                            if en {
                                format!(
                                    "Your {n} most recent different {} \u{b7} click to open",
                                    if n == 1 { "page" } else { "pages" }
                                )
                            } else {
                                format!(
                                    "{n} halaman terakhir yang berbeda \u{b7} klik untuk membuka"
                                )
                            },
                        ));
                        for i in &self.history_continue_indices {
                            let x = &self.store.history[*i];
                            rows.push((
                                plain(&history_display_title_with(&x.title, &x.url, always_punycode)),
                                plain(&panel_address_label(&x.url, always_punycode, en)),
                            ));
                        }
                    }
                    if hasil.indices.is_empty() {
                        rows.push(if filter_active {
                            (
                                if en {
                                    format!(
                                        "No history matches \u{201c}{}\u{201d}",
                                        plain(self.history_search_query.trim())
                                    )
                                } else {
                                    format!(
                                        "Tidak ada riwayat yang cocok dengan \u{201c}{}\u{201d}",
                                        plain(self.history_search_query.trim())
                                    )
                                },
                                count,
                            )
                        } else {
                            (
                                if en {
                                    "No history yet.".into()
                                } else {
                                    "Belum ada riwayat.".into()
                                },
                                if en {
                                    "Pages you visit in this profile will appear here".into()
                                } else {
                                    "Halaman yang dikunjungi di profil ini akan tampil di sini".into()
                                },
                            )
                        });
                    }
                    for i in &hasil.indices {
                        let x = &self.store.history[*i];
                        rows.push((
                            plain(&history_display_title_with(&x.title, &x.url, always_punycode)),
                            plain(&panel_address_label(&x.url, always_punycode, en)),
                        ));
                        let armed = self.history_delete_confirm.as_ref()
                            == Some(&(
                                *i,
                                x.title.clone(),
                                x.url.clone(),
                                x.at_unix,
                            ));
                        rows.push(if armed {
                            (
                                if en {
                                    "Click again to delete from history".into()
                                } else {
                                    "Klik lagi untuk menghapus dari riwayat"
                                        .into()
                                },
                                if en {
                                    "Only this history entry will be deleted. Cookies, cache, and bookmarks will not be deleted."
                                        .into()
                                } else {
                                    "Hanya entri riwayat ini yang dihapus. Cookie, cache, dan bookmark tidak ikut terhapus."
                                        .into()
                                },
                            )
                        } else {
                            (
                                if en {
                                    "Delete this entry".into()
                                } else {
                                    "Hapus entri ini".into()
                                },
                                plain(&history_display_title_with(&x.title, &x.url, always_punycode)),
                            )
                        });
                    }
                    (title, rows)
                }
                Panel::Downloads => {
                    let ops: Vec<_> = self.download_ops.borrow().clone();
                    let now_ms = self.started_at.elapsed().as_millis() as u64;
                    (
                    if en {
                        "Downloads (click a row: pause, resume, open folder; open file and open folder below a finished entry, cancel below an active entry, retry below a failed or cancelled one)"
                    } else {
                        "Unduhan (klik baris: jeda, lanjutkan, buka folder; buka berkas dan buka folder di bawah entri selesai, batalkan di bawah entri aktif, coba lagi di bawah yang gagal atau dibatalkan)"
                    }
                    .into(),
                    if self.downloads.is_empty() {
                        vec![(
                            if en {
                                "No downloads yet.".into()
                            } else {
                                "Belum ada unduhan.".into()
                            },
                            String::new(),
                        )]
                    } else {
                    let mut panel = Vec::new();
                    // Baris bersihkan hanya bila ada entri
                    // terminal; yang dipersenjatai menyebut
                    // jumlah persis snapshot-nya dan jujur
                    // berkas tetap ada, berjalan/jeda tetap
                    // di daftar.
                    let terminal = self
                        .downloads
                        .iter()
                        .filter(|d| download_terminal(&d.state))
                        .count();
                    if terminal > 0 {
                        panel.push(match &self.download_clear_confirm {
                            Some((snapshot, _)) => {
                                let n = snapshot.len();
                                (
                                    if en {
                                        format!("Clear {n} finished, failed and cancelled entries?")
                                    } else {
                                        format!("Bersihkan {n} catatan selesai, gagal, dan dibatalkan?")
                                    },
                                    if en {
                                        format!("Only these {n} finished, failed and cancelled download records are removed from the list. Downloaded files stay. Running or paused downloads stay in the list.")
                                    } else {
                                        format!("Hanya {n} catatan unduhan selesai, gagal, dan dibatalkan ini yang dihapus dari daftar. Berkas yang sudah terunduh tetap ada. Unduhan yang berjalan atau dijeda tetap di daftar.")
                                    },
                                )
                            }
                            None => (
                                if en {
                                    "Clear finished, failed and cancelled".into()
                                } else {
                                    "Bersihkan yang selesai, gagal, dan dibatalkan".into()
                                },
                                if en {
                                    format!("{terminal} entries \u{b7} files stay")
                                } else {
                                    format!("{terminal} catatan \u{b7} berkas tetap ada")
                                },
                            ),
                        });
                    }
                    panel.extend(
                    self.downloads
                        .iter()
                        .rev()
                        .enumerate()
                        .flat_map(|(pos, d)| {
                            let ada_op =
                                download_op_lookup(&ops, &d.path, &d.name).is_some();
                            let label = if d.missing {
                                if en { "file not found" } else { "berkas tidak ditemukan" }
                            } else {
                                match (d.state.as_str(), en) {
                                    ("jalan", true) => "downloading",
                                    ("jalan", false) => "berjalan",
                                    ("jeda", true) => "paused",
                                    ("jeda", false) => "jeda",
                                    ("selesai", true) => "done",
                                    ("selesai", false) => "selesai",
                                    ("gagal", true) => "failed",
                                    ("gagal", false) => "gagal",
                                    ("dibatalkan", true) => "cancelled",
                                    ("dibatalkan", false) => "dibatalkan",
                                    _ => "gagal",
                                }
                            };
                            // Persen hanya kalau total diketahui;
                            // total tidak diketahui tampil byte
                            // diterima saja, tanpa persen karangan.
                            let ukuran = match download_percent(d.received, d.total) {
                                Some(p) if d.state == "jalan" || d.state == "jeda" => {
                                    format!(
                                        "{p}% · {} / {}",
                                        format_bytes(d.received),
                                        format_bytes(d.total)
                                    )
                                }
                                _ if d.received > 0 => format_bytes(d.received),
                                _ => String::new(),
                            };
                            // Kecepatan + ETA hanya buat unduhan
                            // berjalan yang operation-nya masih
                            // dipegang (yang sudah dilepas tidak
                            // dijanjikan angka); jeda/terminal
                            // kosong dari logic-nya sendiri.
                            let kecepatan = if ada_op {
                                download_speed_label(
                                    &d.speed,
                                    &d.state,
                                    d.received,
                                    d.total,
                                    now_ms,
                                    en,
                                )
                            } else {
                                String::new()
                            };
                            let petunjuk = match download_click_action(
                                &d.state,
                                d.can_resume,
                            ) {
                                DownloadClick::Pause if ada_op => {
                                    if en { "click to pause" } else { "klik jeda" }
                                }
                                DownloadClick::Resume if ada_op => {
                                    if en { "click to resume" } else { "klik lanjutkan" }
                                }
                                DownloadClick::OpenFolder if !d.missing => {
                                    if en { "click to open folder" } else { "klik buka folder" }
                                }
                                _ => "",
                            };
                            let mut sub = label.to_string();
                            for bagian in
                                [ukuran.as_str(), kecepatan.as_str(), petunjuk, d.path.as_str()]
                            {
                                if !bagian.is_empty() {
                                    sub.push_str(" · ");
                                    sub.push_str(bagian);
                                }
                            }
                            let mut rows = vec![(d.name.clone(), sub)];
                            if download_cancelable(&d.state) {
                                let idx = self.downloads.len() - 1 - pos;
                                let armed = matches!(
                                    &self.download_cancel_confirm,
                                    Some((i, n, p, st, u, _))
                                        if *i == idx && *n == d.name
                                            && *p == d.path && *st == d.state
                                            && *u == d.url
                                );
                                rows.push(if !ada_op {
                                    // Operation sudah dilepas
                                    // lewat batas 32: label jujur,
                                    // kliknya tidak mengubah
                                    // state seolah batal.
                                    (
                                        if en {
                                            "Cannot be cancelled from this panel".into()
                                        } else {
                                            "Tidak bisa dibatalkan dari panel".into()
                                        },
                                        if en {
                                            format!(
                                                "{} \u{b7} its operation was already released",
                                                d.name
                                            )
                                        } else {
                                            format!(
                                                "{} \u{b7} operation-nya sudah dilepas",
                                                d.name
                                            )
                                        },
                                    )
                                } else if armed {
                                    (
                                        if en {
                                            "Cancel this download? Click again to cancel"
                                                .into()
                                        } else {
                                            "Batalkan unduhan ini? Klik lagi untuk membatalkan"
                                                .into()
                                        },
                                        if en {
                                            format!(
                                                "{} \u{b7} a partial file may remain and the download cannot be resumed",
                                                d.name
                                            )
                                        } else {
                                            format!(
                                                "{} \u{b7} berkas parsial mungkin tertinggal dan unduhan tidak bisa dilanjutkan",
                                                d.name
                                            )
                                        },
                                    )
                                } else {
                                    (
                                        if en {
                                            "Cancel download".into()
                                        } else {
                                            "Batalkan unduhan".into()
                                        },
                                        d.name.clone(),
                                    )
                                });
                            } else if download_terminal(&d.state) {
                                let idx = self.downloads.len() - 1 - pos;
                                // Selesai: buka berkas lalu buka
                                // folder dulu, hapus destruktif
                                // terakhir. Berkas berisiko
                                // labelnya "Buka berkas…" dan
                                // klik pertama hanya
                                // mempersenjatai konfirmasi di
                                // baris yang sama. Entri privat/
                                // Sekali Pakai selesai tinggal
                                // selama sesinya hidup, path
                                // hanya di memori.
                                if download_openable(&d.state) {
                                    let privat = if d.kind != Kind::Normal {
                                        if en {
                                            " · private, this session only; the entry is gone after a restart, the file stays in the Downloads folder"
                                        } else {
                                            " · privat, hanya sesi ini; entri hilang setelah restart, berkasnya tetap ada di folder Unduhan"
                                        }
                                    } else {
                                        ""
                                    };
                                    let berisiko = download_file_risky(&d.name);
                                    let armed = matches!(
                                        &self.download_open_confirm,
                                        Some((i, n, p, st, u, _))
                                            if *i == idx && *n == d.name
                                                && *p == d.path && *st == d.state
                                                && *u == d.url
                                    );
                                    rows.push(if armed {
                                        (
                                            if en {
                                                "Open this file? Click again to open".into()
                                            } else {
                                                "Buka berkas ini? Klik lagi untuk membuka".into()
                                            },
                                            if en {
                                                format!(
                                                    "{} · this file can run a program or macro; Windows security warnings still apply{privat}",
                                                    d.name
                                                )
                                            } else {
                                                format!(
                                                    "{} · berkas ini dapat menjalankan program/makro; peringatan keamanan Windows tetap tampil{privat}",
                                                    d.name
                                                )
                                            },
                                        )
                                    } else if berisiko {
                                        (
                                            if en {
                                                "Open file\u{2026}".into()
                                            } else {
                                                "Buka berkas\u{2026}".into()
                                            },
                                            if en {
                                                format!(
                                                    "{} · this file can run a program or macro; click to confirm{privat}",
                                                    d.name
                                                )
                                            } else {
                                                format!(
                                                    "{} · berkas ini dapat menjalankan program/makro; klik buat konfirmasi{privat}",
                                                    d.name
                                                )
                                            },
                                        )
                                    } else {
                                        (
                                            if en {
                                                "Open file".into()
                                            } else {
                                                "Buka berkas".into()
                                            },
                                            if d.missing {
                                                format!(
                                                    "{} · {}{privat}",
                                                    d.name,
                                                    download_missing_file_label(en)
                                                )
                                            } else {
                                                format!("{}{privat}", d.name)
                                            },
                                        )
                                    });
                                    rows.push((
                                        if en {
                                            "Open folder".into()
                                        } else {
                                            "Buka folder".into()
                                        },
                                        if d.missing {
                                            format!(
                                                "{} · {}{privat}",
                                                d.name,
                                                download_missing_file_label(en)
                                            )
                                        } else {
                                            format!("{}{privat}", d.name)
                                        },
                                    ));
                                }
                                // Coba lagi aksi utama dulu,
                                // hapus destruktif terakhir.
                                if download_retryable(&d.state) {
                                    let percobaan = if d.retries > 0 {
                                        if en {
                                            format!(" · attempt {}", d.retries + 1)
                                        } else {
                                            format!(" · percobaan ke-{}", d.retries + 1)
                                        }
                                    } else {
                                        String::new()
                                    };
                                    rows.push(if d.retry_pending.is_some() {
                                        (
                                            if en {
                                                "Preparing retry".into()
                                            } else {
                                                "Menyiapkan coba lagi".into()
                                            },
                                            format!("{}{percobaan}", d.name),
                                        )
                                    } else if !download_retry_url_ok(&d.url) {
                                        (
                                            if en {
                                                "Retry".into()
                                            } else {
                                                "Coba lagi".into()
                                            },
                                            if en {
                                                format!("{} · this address can't be retried{percobaan}", d.name)
                                            } else {
                                                format!("{} · alamat tidak bisa dicoba lagi{percobaan}", d.name)
                                            },
                                        )
                                    } else {
                                        (
                                            if en {
                                                "Retry".into()
                                            } else {
                                                "Coba lagi".into()
                                            },
                                            if d.kind != Kind::Normal {
                                                if en {
                                                    format!("{} · private, this session only; the entry is gone when the session closes, the downloaded file stays in the Downloads folder{percobaan}", d.name)
                                                } else {
                                                    format!("{} · privat, hanya sesi ini; entri hilang saat sesi ditutup, berkas hasil tetap di folder Unduhan{percobaan}", d.name)
                                                }
                                            } else if en {
                                                format!("{} · a new download from the saved address; the old partial file is not deleted{percobaan}", d.name)
                                            } else {
                                                format!("{} · unduhan baru dari alamat tersimpan; berkas parsial lama tidak dihapus{percobaan}", d.name)
                                            },
                                        )
                                    });
                                }
                                let armed = matches!(
                                    &self.download_delete_confirm,
                                    Some((i, n, p, st, u, _))
                                        if *i == idx && *n == d.name
                                            && *p == d.path && *st == d.state
                                            && *u == d.url
                                );
                                rows.push(if armed {
                                    (
                                        if en {
                                            "Remove from the download list?".into()
                                        } else {
                                            "Hapus dari daftar unduhan?".into()
                                        },
                                        if en {
                                            "Only this entry is removed. The file on this device stays."
                                                .into()
                                        } else {
                                            "Hanya entri ini yang dihapus. Berkas di perangkat tetap ada."
                                                .into()
                                        },
                                    )
                                } else {
                                    (
                                        if en {
                                            "Remove from list".into()
                                        } else {
                                            "Hapus dari daftar".into()
                                        },
                                        d.name.clone(),
                                    )
                                });
                            }
                            rows
                        })
                        .collect::<Vec<_>>(),
                    );
                    panel
                    }
                    )
                }
                Panel::Settings => {
                    let s = &self.store.settings;
                    let on = |b: bool| if b { "ON" } else { "OFF" }.to_string();
                    (
                        if en { "Settings (click to change)" } else { "Pengaturan (klik untuk ubah)" }.into(),
                        vec![
                            (if en { "Dark mode" } else { "Mode gelap" }.into(), on(s.dark)),
                            (if en { "Language" } else { "Bahasa" }.into(), s.lang.clone()),
                            (if en { "Memory limit (MB)" } else { "Batas memori (MB)" }.into(), s.memory_limit_mb.to_string()),
                            (if en { "Sleep idle tabs (minutes, target max 3 clean tabs awake)" } else { "Tidurkan tab idle (menit, target maks 3 tab bersih bangun)" }.into(), s.idle_sleep_minutes.to_string()),
                            (if en { "Single-use tab timer (minutes)" } else { "Timer Tab Sekali Pakai (menit)" }.into(), s.sekali_pakai_minutes.to_string()),
                            (if en { "Encrypted DNS (applies on restart)" } else { "DNS terenkripsi (berlaku sesudah dibuka ulang)" }.into(), s.dns.clone()),
                            (if en { "Search engine (private tabs use the same choice)" } else { "Mesin pencari (tab privat ikut pilihan ini)" }.into(), search_engine_label(&s.search_engine).into()),
                            (if en { "Block ads/trackers" } else { "Blokir iklan/tracker" }.into(), on(s.adblock)),
                            (if en { "Profile (applies on restart)" } else { "Profil (berlaku sesudah dibuka ulang)" }.into(), if self.profile == s.profile { self.profile.clone() } else if en { format!("active: {} \u{b7} on restart: {}", self.profile, s.profile) } else { format!("aktif: {} \u{b7} sesudah dibuka ulang: {}", self.profile, s.profile) }),
                            (if en { "Extensions (unpacked, restart)" } else { "Ekstensi (folder unpacked, buka ulang)" }.into(), on(s.extensions)),
                            (if en { "Manage extensions (install, permissions, on/off per extension)" } else { "Kelola ekstensi (pasang, izin, aktif/nonaktif per ekstensi)" }.into(), format!("{} {}", scan_extensions().len(), if en { "installed" } else { "terpasang" })),
                            (if en { "Save passwords and autofill forms (private and Single-use tabs are always off; turning this off does not delete what is already saved)" } else { "Simpan kata sandi dan isi otomatis formulir (tab privat dan Sekali Pakai selalu mati; mematikan tidak menghapus yang sudah tersimpan)" }.into(), on(s.password_autofill)),
                            (
                                if self.confirm_clear_history {
                                    if en { "Sure? This profile's history will be permanently deleted. Click again to delete.".into() } else { "Yakin? Riwayat profil aktif akan dihapus permanen. Klik lagi untuk menghapus.".into() }
                                } else if en { "Clear browsing history for this profile only (cookies and cache are kept)".into() } else { "Hapus riwayat penjelajahan profil ini saja (cookie dan cache tetap tersimpan)".into() },
                                format!("{} {}", self.store.history.len(), if en { "entries" } else { "entri" }),
                            ),
                            (
                                if self.confirm_clear_site_data {
                                    if en { "Sure? Cookies, cache and site storage for this profile will be deleted: sites will sign you out and their offline data and local drafts will be lost. Click again to delete.".into() } else { "Yakin? Cookie, cache, dan penyimpanan situs profil ini akan dihapus: situs mengeluarkan kamu dan data offline serta draf lokal situs hilang. Klik lagi untuk menghapus.".into() }
                                } else if self.store.clear_site_data_pending() {
                                    if en { "Site data marked for deletion: it clears when the first site tab opens".into() } else { "Data situs ditandai buat dihapus: dibersihkan saat tab situs pertama dibuka".into() }
                                } else if en { "Clear cookies, cache and site storage for this profile only (bookmarks and downloads are kept)".into() } else { "Hapus cookie, cache, dan penyimpanan situs profil ini saja (bookmark dan unduhan tetap tersimpan)".into() },
                                self.profile.clone(),
                            ),
                            (if en { "Always show international addresses as punycode (xn--); off shows Unicode only when the homograph guard is sure" } else { "Selalu tampilkan alamat internasional sebagai punycode (xn--); mati berarti Unicode hanya bila penjaga homograf yakin aman" }.into(), on(s.always_punycode)),
                            (if en { "Theme (shell and home sky; home sky reacts to clock and RAM)" } else { "Tema (shell dan langit beranda; langit bereaksi jam dan RAM)" }.into(), theme_label(s.theme_id(), en).into()),
                            (if s.wallpaper.is_empty() {
                                if en { "Home wallpaper (click to choose an image)".into() } else { "Wallpaper beranda (klik buat pilih gambar)".into() }
                            } else if en { "Home wallpaper (click to remove, back to the sky)".into() } else { "Wallpaper beranda (klik buat hapus, kembali ke langit)".into() },
                             if s.wallpaper.is_empty() {
                                 if en { "sky".into() } else { "langit".into() }
                             } else {
                                 std::path::Path::new(&s.wallpaper).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| s.wallpaper.clone())
                             }),
                        ],
                    )
                }
                Panel::Extensions => {
                    let s = &self.store.settings;
                    let mut rows = vec![(
                        if en { "Extensions master switch (applies on restart; unsigned, can read and change pages)".into() } else { "Sakelar utama ekstensi (berlaku sesudah dibuka ulang; tak bertanda tangan, bisa membaca dan mengubah halaman)".into() },
                        if s.extensions { "ON".into() } else { "OFF".into() },
                    )];
                    for info in scan_extensions() {
                        let state = if !info.valid {
                            if en { "INVALID, not loaded" } else { "TIDAK VALID, tidak dimuat" }
                        } else if s.disabled_extensions.contains(&info.folder) {
                            "OFF"
                        } else if s.extensions {
                            "ON"
                        } else {
                            if en { "ready (master OFF)" } else { "siap (sakelar utama OFF)" }
                        };
                        let perms = if info.permissions.is_empty() {
                            if en { "no permissions declared".to_string() } else { "tidak ada izin dinyatakan".to_string() }
                        } else {
                            info.permissions.join(", ")
                        };
                        rows.push((
                            format!("{} {} · {}", info.name, info.version, state),
                            if info.valid {
                                format!("{} · {}", if en { "permissions" } else { "izin" }, perms)
                            } else {
                                info.error.clone()
                            },
                        ));
                    }
                    if rows.len() == 1 {
                        rows.push((
                            if en { "No extensions installed yet".into() } else { "Belum ada ekstensi terpasang".into() },
                            if en { "Install from a folder containing manifest.json using the button above".into() } else { "Pasang dari folder berisi manifest.json lewat tombol di atas".into() },
                        ));
                    }
                    (if en { "Extensions (click an extension to turn it on/off, applies on restart)".into() } else { "Ekstensi (klik ekstensi buat aktif/nonaktif, berlaku sesudah dibuka ulang)".into() }, rows)
                }
                Panel::Tabs => {
                    // Hanya tab sejenis tab aktif (normal
                    // termasuk beranda normal, privat hanya
                    // privat, Sekali Pakai hanya Sekali
                    // Pakai), urutan strip kiri-ke-kanan,
                    // disaring metadata memori saja maks 50.
                    // Peta baris ke indeks asli + id disimpan
                    // buat klik/Enter render ini.
                    let active_kind = self
                        .tabs
                        .get(self.active)
                        .map(|t| t.kind.as_str())
                        .unwrap_or("");
                    let candidates: Vec<usize> = self
                        .tabs
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| {
                            tab_search_includes(active_kind, t.kind.as_str())
                        })
                        .map(|(i, _)| i)
                        .collect();
                    // Alamat yang disaring sama dengan yang
                    // tampil di sub-baris (display_url), jadi
                    // isi data URL tidak bocor ke panel.
                    let entries: Vec<(String, String)> = candidates
                        .iter()
                        .map(|i| {
                            let t = &self.tabs[*i];
                            (t.title.clone(), display_url_with(&t.url, always_punycode))
                        })
                        .collect();
                    let refs: Vec<(&str, &str)> = entries
                        .iter()
                        .map(|(t, u)| (t.as_str(), u.as_str()))
                        .collect();
                    let matched = filter_open_tabs(
                        &refs,
                        &self.tab_search_query,
                        MAX_TAB_SEARCH_RESULTS,
                    );
                    self.tab_search_indices = matched
                        .indices
                        .iter()
                        .map(|pos| candidates[*pos])
                        .collect();
                    self.tab_search_ids = self
                        .tab_search_indices
                        .iter()
                        .map(|i| self.tabs[*i].id)
                        .collect();
                    // Sorotan terikat id: tetap di tab yang
                    // sama selama masih cocok, hilang jatuh
                    // ke hasil pertama (masukan Khonsu).
                    self.tab_search_highlight = tab_search_highlight_row(
                        &self.tab_search_ids,
                        self.tab_search_highlight,
                    )
                    .map(|row| self.tab_search_ids[row]);
                    // Label + hitungan jujur "N dari M tab"
                    // (masukan Bragi); tampilan yang dipotong
                    // batas 50 disebut apa adanya.
                    let count = tab_search_count_label(
                        matched.total,
                        candidates.len(),
                        en,
                    );
                    let shown_note = if matched.total > matched.indices.len() {
                        if en {
                            format!(", {} shown", matched.indices.len())
                        } else {
                            format!(", {} ditampilkan", matched.indices.len())
                        }
                    } else {
                        String::new()
                    };
                    let title = if en {
                        format!(
                            "Search open tabs · {count}{shown_note} (type in the address bar, arrow keys choose, Enter jumps)"
                        )
                    } else {
                        format!(
                            "Cari tab terbuka · {count}{shown_note} (ketik di bilah alamat, panah atas/bawah memilih, Enter lompat)"
                        )
                    };
                    if matched.indices.is_empty() {
                        // Baris jujur tanpa indeks: klik/Enter
                        // tidak melakukan apa-apa.
                        return (
                            title,
                            vec![(
                                if en {
                                    "No matching tabs".into()
                                } else {
                                    "Tidak ada tab cocok".into()
                                },
                                if en {
                                    "Change the search text in the address bar".into()
                                } else {
                                    "Ubah kata pencarian di bilah alamat".into()
                                },
                            )],
                        );
                    }
                    let rows = matched
                        .indices
                        .iter()
                        .map(|pos| {
                            let index = candidates[*pos];
                            let t = &self.tabs[index];
                            let url = &entries[*pos].1;
                            // Judul kosong tampil host+path
                            // (masukan Forseti), pola riwayat.
                            let main = history_display_title_with(&t.title, url, always_punycode);
                            // Penanda di sub-baris sebelum
                            // alamat: aktif, pin, grup, bisu,
                            // tidur. Judul sama dibedakan
                            // alamatnya di sub yang sama.
                            let mut marks: Vec<String> = Vec::new();
                            if index == self.active {
                                marks.push(
                                    if en { "active" } else { "aktif" }.into(),
                                );
                            }
                            if t.pinned {
                                marks.push("pin".into());
                            }
                            if let Some(g) = &t.group {
                                marks.push(if en {
                                    format!("group {g}")
                                } else {
                                    format!("grup {g}")
                                });
                            }
                            if t.muted {
                                marks.push(
                                    if en { "muted" } else { "bisu" }.into(),
                                );
                            }
                            if t.view.is_none() && t.url != HOME_URL {
                                marks.push(
                                    if en { "sleeping" } else { "tidur" }.into(),
                                );
                            }
                            marks.push(url.clone());
                            (main, marks.join(" · "))
                        })
                        .collect();
                    (title, rows)
                }
                Panel::Reader => {
                    // Baris = (teks, jenis blok) buat lukisan
                    // membungkus native; klik baris tidak
                    // navigasi. Judul dokumen baris pertama,
                    // penanda terpotong baris terakhir.
                    let title = if en { "Reader mode" } else { "Mode baca" }.into();
                    if self.reader_unavailable {
                        self.reader_link_rows.clear();
                        self.reader_toc_rows.clear();
                        self.reader_note_rows.clear();
                        self.reader_block_rows.clear();
                        self.reader_note_return = None;
                        self.reader_fold_rows.clear();
                        return (
                            title,
                            vec![(
                                reader_unavailable_label(self.reader_reason, en)
                                    .into(),
                                "note".into(),
                            )],
                        );
                    }
                    let Some(doc) = &self.reader_doc else {
                        self.reader_link_rows.clear();
                        self.reader_toc_rows.clear();
                        self.reader_note_rows.clear();
                        self.reader_block_rows.clear();
                        self.reader_note_return = None;
                        self.reader_fold_rows.clear();
                        return (
                            title,
                            vec![(
                                if en {
                                    "Reading this page…".into()
                                } else {
                                    "Membaca halaman ini…".into()
                                },
                                "note".into(),
                            )],
                        );
                    };
                    let mut rows: Vec<(String, String)> = Vec::new();
                    // Judul yang sama persis dengan blok
                    // pertama tidak ditampilkan dobel.
                    if !doc.title.is_empty()
                        && doc.blocks.first().map(|b| b.text.as_str())
                            != Some(doc.title.as_str())
                    {
                        rows.push((doc.title.clone(), "title".into()));
                    }
                    // Potret sesaat disebut apa adanya di
                    // awal: hanya teks yang sudah terbuka,
                    // tidak ada isi paywall/login/iframe yang
                    // diambil, dan media halaman yang masih
                    // jalan tidak disembunyikan.
                    rows.push((reader_snapshot_label(en).into(), "note".into()));
                    if doc.media_active {
                        rows.push((reader_media_label(en).into(), "note".into()));
                    }
                    // Daftar isi di awal panel bila heading
                    // h2-h6 tidak kosongnya minimal 4 (Frigg;
                    // h1 judul tidak masuk, Bragi): kepala
                    // berlabel bahasa UI + jumlah, entri
                    // bernomor buatan UI urutan dokumen
                    // termasuk kembar, indentasi relatif
                    // terdangkal dibatasi lewat jenis
                    // toc0-toc3. Di atas 10 entri awalnya
                    // tertutup, kepala diklik buat membuka/
                    // melipat. Klik entri hanya menggulir
                    // panel ini ke baris heading persisnya
                    // lewat indeks blok, bukan teksnya.
                    // Lipatan details yang sedang terbuka:
                    // keadaan awal atribut open ditimpa
                    // pilihan user di panel ini, memori saja.
                    // Blok di dalam lipatan tertutup tidak
                    // jadi baris dan tidak bocor ke daftar
                    // isi/daftar catatan/baris klik; judul
                    // lipatannya tetap tampil buat diklik.
                    let open_folds = reader_open_folds(
                        doc,
                        &self.reader_fold_overrides,
                    );
                    let kind_at = |kind: &str, depth: usize| -> String {
                        if depth > 0 {
                            format!("{kind}#{depth}")
                        } else {
                            kind.to_string()
                        }
                    };
                    let toc = reader_toc_entries_visible(doc, &open_folds);
                    let toc_open = self
                        .reader_toc_open
                        .unwrap_or(toc.len() <= READER_TOC_OPEN_MAX);
                    let mut toc_rows: Vec<(usize, Option<usize>)> = Vec::new();
                    let mut toc_entry_rows: Vec<(usize, usize)> = Vec::new();
                    if !toc.is_empty() {
                        toc_rows.push((rows.len(), None));
                        rows.push((
                            format!(
                                "{} {}",
                                if toc_open { "▾" } else { "▸" },
                                reader_toc_label(toc.len(), en)
                            ),
                            "tochead".into(),
                        ));
                        if toc_open {
                            for (i, entry) in toc.iter().enumerate() {
                                toc_entry_rows
                                    .push((rows.len(), entry.block_index));
                                rows.push((
                                    reader_toc_entry_label(i + 1, &entry.text),
                                    format!("toc{}", entry.indent),
                                ));
                            }
                        }
                    }
                    // Baris tautan tampil dengan host tujuan
                    // sebenarnya dan nomor barisnya dipetakan
                    // buat klik; peta dibangun dari dokumen
                    // yang sama persis dengan yang dilukis.
                    // Istilah dt dan definisi dd yang sudah
                    // divalidasi berkelompok di host lewat
                    // apa adanya: native melukis dt tebal rata
                    // kiri dan dd menjorok, tautan/gambar/
                    // penanda catatan lampirannya baris
                    // tersendiri sesudahnya seperti blok lain.
                    // Baris tiap blok dicatat buat tujuan
                    // lompatan daftar isi dan catatan.
                    // Catatan kaki/endnote berpasangan:
                    // penandanya baris berlabel buatan UI
                    // sesudah blok yang memuatnya, isinya
                    // dikumpul di daftar catatan akhir panel
                    // urut penanda pertama muncul (tautan
                    // http/https di dalam catatan ikut di
                    // bawah isinya). Penanda tanpa isi tidak
                    // jadi baris klik, catatan tanpa penanda
                    // tetap teks biasa di posisinya. Klik
                    // penanda menggulir ke isinya, klik isi
                    // kembali ke penanda asal persisnya;
                    // tanpa navigasi/fragment/riwayat/proses
                    // baru.
                    let notes = reader_notes_visible(doc, &open_folds);
                    let mut in_notes = vec![false; doc.blocks.len()];
                    for note in &notes {
                        in_notes[note.note_block_index] = true;
                        let mut j = note.note_block_index + 1;
                        while j < doc.blocks.len()
                            && doc.blocks[j].kind == "a"
                        {
                            in_notes[j] = true;
                            j += 1;
                        }
                    }
                    let mut link_rows: Vec<(usize, String)> = Vec::new();
                    let mut note_rows: Vec<(usize, usize, Option<usize>)> =
                        Vec::new();
                    let mut block_rows: Vec<Option<usize>> =
                        vec![None; doc.blocks.len()];
                    let mut fold_rows: Vec<(usize, usize)> = Vec::new();
                    for (i, b) in doc.blocks.iter().enumerate() {
                        if in_notes[i]
                            || !reader_block_visible(b, &open_folds)
                        {
                            continue;
                        }
                        let depth = b.fold_path.len();
                        if b.kind == "fnref" {
                            if let Some(note) = notes
                                .iter()
                                .find(|n| n.ref_block_indices.contains(&i))
                            {
                                block_rows[i] = Some(rows.len());
                                note_rows.push((
                                    rows.len(),
                                    note.note_block_index,
                                    Some(i),
                                ));
                                rows.push((
                                    reader_note_ref_label(note.number, en),
                                    kind_at("fnref", depth),
                                ));
                            }
                            continue;
                        }
                        block_rows[i] = Some(rows.len());
                        if b.kind == "summary" {
                            // Judul lipatan details berlabel
                            // chevron buatan UI; kliknya
                            // membuka/menutup isi di panel
                            // ini. Tautan di dalam summary
                            // baris a tersendiri sesudahnya.
                            fold_rows.push((rows.len(), b.fold_id));
                            rows.push((
                                reader_summary_label(
                                    &b.text,
                                    open_folds.contains(&b.fold_id),
                                    en,
                                ),
                                kind_at("summary", depth),
                            ));
                        } else if b.kind == "address" {
                            // Blok kontak address: label
                            // kepala buatan UI di barisnya
                            // sendiri di luar isi, baris-baris
                            // kontaknya di bawahnya menjorok
                            // dengan garis kiri yang sama.
                            // Tautan http/https di dalamnya
                            // baris a tersendiri sesudahnya;
                            // mailto/tel tetap teks kontak
                            // biasa, tidak bisa diklik.
                            rows.push((
                                reader_address_label(en).into(),
                                kind_at("addresshead", depth),
                            ));
                            rows.push((
                                b.text.clone(),
                                kind_at("address", depth),
                            ));
                        } else if b.kind == "aside" {
                            // Catatan samping aside artikel:
                            // label kecil buatan UI di barisnya
                            // sendiri di atas isi, isinya di
                            // bawahnya menjorok sebaris kolom
                            // dengan garis kiri yang sama.
                            // Tautan http/https di dalamnya
                            // baris a tersendiri sesudahnya;
                            // mailto/tel tetap teks biasa,
                            // tidak bisa diklik.
                            rows.push((
                                reader_aside_label(en).into(),
                                kind_at("asidehead", depth),
                            ));
                            rows.push((
                                b.text.clone(),
                                kind_at("aside", depth),
                            ));
                        } else if b.kind == "math" {
                            // Rumus MathML display=block/
                            // berdiri sendiri: label kecil
                            // buatan UI di barisnya sendiri
                            // di atas isi, isinya di bawahnya
                            // menjorok sebaris kolom dengan
                            // garis kiri yang sama. Rumus
                            // hanya-gambar berteks kosong
                            // tampil berlabel UI tidak
                            // terbaca, gambarnya tidak pernah
                            // dimuat. Tautan/annotation di
                            // dalam rumus teks saja, tidak
                            // pernah jadi baris klik.
                            rows.push((
                                reader_math_label(en).into(),
                                kind_at("mathhead", depth),
                            ));
                            rows.push((
                                if b.text.is_empty() {
                                    reader_math_unreadable_label(en)
                                        .into()
                                } else {
                                    b.text.clone()
                                },
                                kind_at("math", depth),
                            ));
                        } else if b.kind == "video" || b.kind == "audio" {
                            // Penanda media berdiri sendiri:
                            // label kecil buatan UI jujur
                            // tidak dimuat di barisnya
                            // sendiri di atas teks
                            // pendampingnya, menjorok sebaris
                            // kolom dengan garis kiri yang
                            // sama. Tanpa tombol putar,
                            // poster, atau pemutar semu, dan
                            // barisnya tidak pernah jadi
                            // area klik, jadi kliknya tidak
                            // diam-diam memuat media dari
                            // sumber luar.
                            rows.push((
                                reader_media_placeholder_label(
                                    &b.kind, en,
                                )
                                .into(),
                                kind_at("mediahead", depth),
                            ));
                            if !b.text.is_empty() {
                                rows.push((
                                    b.text.clone(),
                                    kind_at("media", depth),
                                ));
                            }
                        } else if b.kind == "mediaextra" {
                            // Ringkasan kelebihan blok media
                            // di atas batas host: label
                            // jumlah buatan UI saja, tidak
                            // bisa diklik dan tidak memuat
                            // sumber media tambahannya.
                            rows.push((
                                reader_media_extra_label(
                                    b.image_count, en,
                                ),
                                kind_at("mediahead", depth),
                            ));
                        } else if b.kind == "embed" {
                            // Penanda sematan berdiri
                            // sendiri: label kecil buatan UI
                            // persis tidak dimuat di barisnya
                            // sendiri, host tujuan http/https
                            // di bawahnya sebagai teks polos
                            // (bukan tautan), lalu teks
                            // pendampingnya, menjorok sebaris
                            // kolom dengan garis kiri yang
                            // sama. Tanpa tombol putar/klik
                            // memuat, favicon, thumbnail, atau
                            // area klik, jadi kliknya tidak
                            // diam-diam memuat sumber luar.
                            rows.push((
                                reader_embed_placeholder_label(en)
                                    .into(),
                                kind_at("embedhead", depth),
                            ));
                            if !b.embed_host.is_empty() {
                                rows.push((
                                    b.embed_host.clone(),
                                    kind_at("embed", depth),
                                ));
                            }
                            if !b.text.is_empty() {
                                rows.push((
                                    b.text.clone(),
                                    kind_at("embed", depth),
                                ));
                            }
                        } else if b.kind == "embedextra" {
                            // Ringkasan kelebihan blok
                            // sematan di atas batas host:
                            // label jumlah buatan UI saja,
                            // tidak bisa diklik dan tidak
                            // memuat sumber sematan
                            // tambahannya.
                            rows.push((
                                reader_embed_extra_label(
                                    b.image_count, en,
                                ),
                                kind_at("embedhead", depth),
                            ));
                        } else if b.kind == "canvas" || b.kind == "svg" {
                            // Penanda grafis berdiri
                            // sendiri: label kecil buatan UI
                            // jujur tidak digambar di
                            // barisnya sendiri di atas teks
                            // pendampingnya, menjorok sebaris
                            // kolom dengan garis kiri yang
                            // sama. Tanpa gambar, tombol, atau
                            // area klik, jadi kliknya tidak
                            // diam-diam menggambar/memuat
                            // apa pun dari halaman.
                            rows.push((
                                reader_graphic_placeholder_label(
                                    &b.kind, en,
                                )
                                .into(),
                                kind_at("graphichead", depth),
                            ));
                            if !b.text.is_empty() {
                                rows.push((
                                    b.text.clone(),
                                    kind_at("graphic", depth),
                                ));
                            }
                        } else if b.kind == "graphicextra" {
                            // Ringkasan kelebihan blok grafis
                            // di atas batas host: label
                            // jumlah buatan UI saja, tidak
                            // bisa diklik dan tidak
                            // menggambar grafis tambahannya.
                            rows.push((
                                reader_graphic_extra_label(
                                    b.image_count, en,
                                ),
                                kind_at("graphichead", depth),
                            ));
                        } else if b.kind == "table" {
                            // Tabel data sederhana satu blok
                            // utuh: caption isi halaman di
                            // atas tabelnya (lebih kecil dan
                            // redup rata kiri di native,
                            // bukan label sistem), lalu tiap
                            // baris sel-selnya urutan kolom
                            // aslinya dengan sel kosong tetap
                            // di posisinya. Baris header
                            // tebal, th di baris campuran
                            // berkurung sudut buatan UI.
                            // Tautan http/https di sel baris a
                            // tersendiri sesudahnya; mailto/
                            // tel tetap teks sel biasa.
                            if !b.table_caption.is_empty() {
                                rows.push((
                                    b.table_caption.clone(),
                                    kind_at("tablecaption", depth),
                                ));
                            }
                            for row in &b.table_rows {
                                let (label, header) =
                                    reader_table_row_label(row, en);
                                rows.push((
                                    label,
                                    kind_at(
                                        if header {
                                            "tablehead"
                                        } else {
                                            "tablerow"
                                        },
                                        depth,
                                    ),
                                ));
                            }
                        } else if b.kind == "hr" {
                            // Pemisah tematik: baris teks
                            // kosong, native melukis garis
                            // pemisah visual buatan UI selebar
                            // kolom teksnya (menjorok hanya
                            // sedalam lipatannya). Bukan teks
                            // tanda hubung atau label halaman,
                            // tidak bisa diklik, dan tidak
                            // masuk daftar isi/catatan.
                            rows.push((
                                String::new(),
                                kind_at("hr", depth),
                            ));
                        } else if b.kind == "qcite" {
                            // Baris sumber kutipan berlabel
                            // buatan UI, jenis qcite membuat
                            // native melukisnya menjorok
                            // menempel kutipannya.
                            rows.push((
                                reader_quote_cite_label(&b.text, en),
                                kind_at("qcite", depth),
                            ));
                        } else if b.kind == "img" {
                            rows.push((reader_image_label_count(&b.text, b.image_count, en), kind_at("note", depth)));
                        } else if b.kind == "a" {
                            link_rows.push((rows.len(), b.url.clone()));
                            rows.push((reader_link_label(&b.text, &b.url), kind_at("a", depth)));
                        } else {
                            rows.push((b.text.clone(), kind_at(&b.kind, depth)));
                        }
                    }
                    if !notes.is_empty() {
                        rows.push((
                            reader_notes_label(notes.len(), en),
                            "notehead".into(),
                        ));
                        for note in &notes {
                            let b = &doc.blocks[note.note_block_index];
                            block_rows[note.note_block_index] =
                                Some(rows.len());
                            note_rows.push((
                                rows.len(),
                                note.ref_block_indices[0],
                                None,
                            ));
                            rows.push((
                                reader_note_label(note.number, &b.text, en),
                                kind_at("fn", b.fold_path.len()),
                            ));
                            let mut j = note.note_block_index + 1;
                            while j < doc.blocks.len()
                                && doc.blocks[j].kind == "a"
                            {
                                let link = &doc.blocks[j];
                                if reader_block_visible(link, &open_folds) {
                                    block_rows[j] = Some(rows.len());
                                    link_rows
                                        .push((rows.len(), link.url.clone()));
                                    rows.push((
                                        reader_link_label(&link.text, &link.url),
                                        kind_at("a", link.fold_path.len()),
                                    ));
                                }
                                j += 1;
                            }
                        }
                    }
                    if doc.truncated {
                        rows.push((
                            reader_truncated_label(en).into(),
                            "note".into(),
                        ));
                    }
                    for (toc_row, block_index) in toc_entry_rows {
                        if let Some(Some(target)) =
                            block_rows.get(block_index)
                        {
                            toc_rows.push((toc_row, Some(*target)));
                        }
                    }
                    self.reader_link_rows = link_rows;
                    self.reader_fold_rows = fold_rows;
                    self.reader_toc_rows = toc_rows;
                    self.reader_note_rows = note_rows;
                    self.reader_block_rows = block_rows;
                    (title, rows)
                }
                Panel::SiteInfo => {
                    // Keamanan koneksi + izin tersimpan
                    // origin aktif + cookie situs aktif,
                    // dari data host/settings profil saja:
                    // nol proses/renderer/fetch baru. Nilai
                    // cookie tidak pernah tampil; detail
                    // sertifikat yang tidak terbaca host
                    // disebut tidak tersedia, tidak
                    // dikarang. Klik baris izin/cabut semua
                    // mencabut langsung; hapus cookie dua
                    // klik. Tab privat/Sekali Pakai hanya
                    // melihat keamanan + catatan sesi, izin
                    // profil normal tidak ditampilkan.
                    let title = if en {
                        "Site information"
                    } else {
                        "Info situs"
                    }
                    .into();
                    self.site_info_delete_row = None;
                    self.site_info_perm_rows.clear();
                    self.site_info_revoke_all_row = None;
                    self.site_info_copy_host_row = None;
                    self.site_info_copy_origin_row = None;
                    self.site_info_copy_full_address_row = None;
                    self.site_info_copy_clean_address_row = None;
                    self.site_info_adblock_row = None;
                    let url = self.site_info_url.clone();
                    let cert_error = self
                        .site_info_tab
                        .and_then(|id| self.cert_error_for(id, &url));
                    let info = site_security_info(&url, cert_error);
                    let security = info.security;
                    let origin = site_origin(&url);
                    let mut rows: Vec<(String, String)> = Vec::new();
                    rows.push((
                        site_security_headline(&info, en),
                        site_security_detail_label(security, en).into(),
                    ));
                    // Host IDN unicode tidak punya origin
                    // ketat buat izin/cookie, tapi identitas
                    // aslinya tetap disebut apa adanya di
                    // sini tanpa path/query/token.
                    if origin.is_none() {
                        if let Some(host) = &info.host {
                            let host = clean_untrusted_text(host, 128);
                            rows.push((
                                format!("{}://{}", info.scheme, host),
                                if en {
                                    format!("Scheme {} \u{b7} host {}", info.scheme, host)
                                } else {
                                    format!("Skema {} \u{b7} host {}", info.scheme, host)
                                },
                            ));
                        }
                    }
                    if let Some(origin) = &origin {
                        let (scheme, authority) =
                            origin.split_once("://").unwrap_or(("", ""));
                        let host = clean_untrusted_text(
                            authority.rsplit('@').next().unwrap_or(""),
                            128,
                        );
                        // Info situs tempat memeriksa
                        // identitas asli: baris utama ikut
                        // tampilan IDN aman, sub-baris selalu
                        // menyebut host kanonis xn-- bila
                        // tampilannya unicode.
                        let display_origin =
                            display_url_with(origin, always_punycode);
                        rows.push((
                            display_origin.clone(),
                            if display_origin != *origin {
                                if en {
                                    format!("Scheme {scheme} · canonical host {host}")
                                } else {
                                    format!("Skema {scheme} · host kanonis {host}")
                                }
                            } else if en {
                                format!("Scheme {scheme} · host {host}")
                            } else {
                                format!("Skema {scheme} · host {host}")
                            },
                        ));
                    }
                    // Rincian penanda bilah alamat: nama
                    // pengguna mirip domain dijelaskan di
                    // sini, host sebenarnya disebut, nama
                    // pengguna dan kata sandi tidak ikut.
                    if let Some(host) = deceptive_username_host(&url) {
                        rows.push((
                            deceptive_username_warning_label(&host, en),
                            deceptive_username_detail_label(&host, en),
                        ));
                    }
                    // Baris "Salin host": judul menyebut
                    // persis nilai yang disalin (host asli
                    // hasil parse + port nonbawaan, tanpa
                    // skema/userinfo/path/query/fragment);
                    // halaman tanpa host barisnya tampil
                    // nonaktif beralasan dan tidak masuk
                    // peta klik.
                    let copy_host = copy_host_value(&url);
                    if copy_host.is_some() {
                        self.site_info_copy_host_row = Some(rows.len());
                    }
                    rows.push(copy_host_row(
                        copy_host.as_deref(),
                        en,
                        self.site_info_kind != Kind::Normal,
                    ));
                    // Baris "Salin origin" tepat sesudah
                    // "Salin host": judul menyebut persis
                    // skema://host[:port nonbawaan] yang
                    // disalin (host IDN kanonis punycode,
                    // tanpa userinfo/path/query/fragment);
                    // halaman tanpa origin http/https
                    // barisnya tampil nonaktif beralasan
                    // dan tidak masuk peta klik.
                    let copy_origin = copy_origin_value(&url);
                    if copy_origin.is_some() {
                        self.site_info_copy_origin_row = Some(rows.len());
                    }
                    rows.push(copy_origin_row(
                        copy_origin.as_deref(),
                        en,
                        self.site_info_kind != Kind::Normal,
                    ));
                    // Baris "Salin alamat lengkap" tepat
                    // sesudah "Salin origin": keterangan
                    // sebelum klik menyebut alamat apa
                    // adanya termasuk path/query/fragment,
                    // hanya userinfo dibuang, dan query
                    // bisa berisi token; judul tidak
                    // menampilkan nilainya. Halaman tanpa
                    // alamat http/https sah barisnya tampil
                    // nonaktif beralasan dan tidak masuk
                    // peta klik.
                    let copy_full_address =
                        copy_full_address_value(&url);
                    if copy_full_address.is_some() {
                        self.site_info_copy_full_address_row =
                            Some(rows.len());
                    }
                    rows.push(copy_full_address_row(
                        copy_full_address.as_deref(),
                        en,
                        self.site_info_kind != Kind::Normal,
                    ));
                    // Baris "Salin alamat bersih" tepat
                    // sesudah "Salin alamat lengkap":
                    // keterangan sebelum klik jujur hanya
                    // parameter pelacak/rahasia yang
                    // dikenal dan userinfo dibuang, path
                    // dan parameter lain tetap ikut jadi
                    // bukan jaminan aman; judul tidak
                    // menampilkan nilainya. Halaman tanpa
                    // alamat http/https sah barisnya tampil
                    // nonaktif beralasan dan tidak masuk
                    // peta klik.
                    let copy_clean_address =
                        copy_clean_address_value(&url);
                    if copy_clean_address.is_some() {
                        self.site_info_copy_clean_address_row =
                            Some(rows.len());
                    }
                    rows.push(copy_clean_address_row(
                        copy_clean_address
                            .as_ref()
                            .map(|(value, _)| value.as_str()),
                        en,
                        self.site_info_kind != Kind::Normal,
                    ));
                    match security {
                        SiteSecurity::Encrypted | SiteSecurity::LocalHttps => rows.push((
                            if en {
                                "Certificate details are not available from the host".into()
                            } else {
                                "Detail sertifikat tidak tersedia dari host".into()
                            },
                            if en {
                                "Only the connection status is read from WebView2; issuer and dates are not shown".into()
                            } else {
                                "Hanya status koneksi yang dibaca dari WebView2; penerbit dan tanggal tidak ditampilkan".into()
                            },
                        )),
                        SiteSecurity::InvalidCertificate(code) => rows.push((
                            if en {
                                "The host reported an invalid certificate".into()
                            } else {
                                "Host melaporkan sertifikat tidak valid".into()
                            },
                            cert_error_category(code, en)
                                .unwrap_or(if en {
                                    "No category available"
                                } else {
                                    "Kategori tidak tersedia"
                                })
                                .into(),
                        )),
                        SiteSecurity::InsecureHttp | SiteSecurity::LocalHttp => rows.push((
                            if en {
                                "No TLS encryption on this connection".into()
                            } else {
                                "Tidak ada enkripsi TLS pada koneksi ini".into()
                            },
                            String::new(),
                        )),
                        SiteSecurity::InternalPage | SiteSecurity::NotAvailable => {}
                    }
                    // Baris adblock situs ini: status
                    // aktif/nonaktif buat situs halaman
                    // ini dan jumlah yang diblokir di tab
                    // ini pada dokumen yang tampil. Tab
                    // normal bisa klik buat toggle
                    // pengecualian situs ini (tersimpan
                    // profil aktif, berlaku permintaan
                    // berikutnya tanpa muat ulang wajib);
                    // tab privat/Sekali Pakai hanya melihat
                    // status + catatan sesi, pengecualian
                    // tersimpan tidak ditampilkan, tidak
                    // berlaku, dan tidak diubah dari sana.
                    if origin.is_some() {
                        let blocked = self
                            .site_info_tab
                            .and_then(|id| {
                                self.tabs.iter().find(|t| t.id == id)
                            })
                            .map(|tab| tab.adblock.blocked.get())
                            .unwrap_or(0);
                        let normal = self.site_info_kind == Kind::Normal;
                        let entry = if normal {
                            self.store
                                .settings
                                .adblock_exception_entry_for_url(&url)
                        } else {
                            None
                        };
                        let can_toggle = normal
                            && (entry.is_some()
                                || host_of(&url)
                                    .and_then(|host| {
                                        canonical_adblock_exception_host(&host)
                                    })
                                    .is_some());
                        if can_toggle {
                            self.site_info_adblock_row = Some(rows.len());
                        }
                        rows.push(adblock_site_label(
                            en,
                            self.store.settings.adblock,
                            entry.as_deref(),
                            blocked,
                            self.site_info_kind.as_str(),
                            can_toggle,
                        ));
                    }
                    if origin.is_some() {
                        let session_note =
                            site_info_session_permissions_label(
                                self.site_info_kind.as_str(),
                                en,
                            );
                        // Tab privat/Sekali Pakai: judul dan
                        // catatan jujur izin tidak disimpan,
                        // tanpa menampilkan atau menyebut
                        // izin tersimpan profil mana pun, dan
                        // izin tersimpan tidak dibaca sama
                        // sekali. Tab normal: catatan
                        // pencabutan lengkap (permintaan
                        // berikutnya, sesi berjalan berhenti
                        // sesudah muat ulang, data yang sudah
                        // diterima situs tidak terhapus);
                        // sesudah semua dicabut catatan yang
                        // sama tanpa ajakan klik.
                        let saved = if session_note.is_some() {
                            Vec::new()
                        } else {
                            self.store
                                .settings
                                .site_permissions_for_origin(&url)
                        };
                        rows.push((
                            match site_info_session_permissions_title(
                                self.site_info_kind.as_str(),
                                en,
                            ) {
                                Some(title) => title.into(),
                                None if en => {
                                    "Saved permissions for this site".into()
                                }
                                None => {
                                    "Izin tersimpan untuk situs ini".into()
                                }
                            },
                            if session_note.is_some() {
                                String::new()
                            } else if saved.is_empty()
                                && !self.site_info_revoked.is_empty()
                            {
                                site_info_revoked_note_label(en).into()
                            } else {
                                site_info_revoke_note_label(en).into()
                            },
                        ));
                        if let Some(note) = session_note {
                            rows.push((note.into(), String::new()));
                        } else {
                            // Baris yang baru dicabut dari
                            // panel ini tetap tampil berlabel
                            // "Tanya dulu", urutan jenis tetap,
                            // dan tidak masuk peta klik (tidak
                            // bisa diklik untuk memberi izin).
                            let perm_rows = site_info_permission_rows(
                                &saved,
                                &self.site_info_revoked,
                            );
                            if perm_rows.is_empty() {
                                rows.push((
                                    site_info_permissions_empty_label(en).into(),
                                    if en {
                                        "This site will ask first".into()
                                    } else {
                                        "Situs ini akan bertanya dulu".into()
                                    },
                                ));
                            } else {
                                for (kind, state) in &perm_rows {
                                    match state {
                                        SitePermissionRowState::AskAgain => {
                                            rows.push((
                                                format!(
                                                    "{} \u{2014} {}",
                                                    kind.label(en),
                                                    site_permission_ask_again_label(en)
                                                ),
                                                site_info_ask_again_detail(
                                                    *kind, en,
                                                )
                                                .into(),
                                            ));
                                        }
                                        SitePermissionRowState::Allowed
                                        | SitePermissionRowState::Denied => {
                                            self.site_info_perm_rows
                                                .push((rows.len(), *kind));
                                            rows.push((
                                                kind.label(en),
                                                format!(
                                                    "{} \u{b7} {}",
                                                    site_permission_decision_label(
                                                        *state
                                                            == SitePermissionRowState::Allowed,
                                                        en
                                                    ),
                                                    if en {
                                                        "click to revoke"
                                                    } else {
                                                        "klik untuk cabut"
                                                    }
                                                ),
                                            ));
                                        }
                                    }
                                }
                                // Cabut semua hanya buat
                                // keputusan yang masih
                                // tersimpan; baris "Tanya dulu"
                                // sudah tidak tersimpan.
                                if !saved.is_empty() {
                                    self.site_info_revoke_all_row =
                                        Some(rows.len());
                                    rows.push((
                                        site_info_revoke_all_label(
                                            saved.len(),
                                            en,
                                        ),
                                        if en {
                                            "Applies right away from the next request".into()
                                        } else {
                                            "Langsung berlaku permintaan berikutnya".into()
                                        },
                                    ));
                                }
                            }
                        }
                    }
                    match self.site_info_state {
                        SiteInfoState::Loading => rows.push((
                            if en {
                                "Loading this site's cookies…".into()
                            } else {
                                "Memuat cookie situs ini…".into()
                            },
                            String::new(),
                        )),
                        SiteInfoState::Unavailable => {
                            if origin.is_some() {
                                rows.push((
                                    if en {
                                        "This site's cookies are not available from the host".into()
                                    } else {
                                        "Cookie situs ini tidak tersedia dari host".into()
                                    },
                                    String::new(),
                                ));
                            }
                        }
                        SiteInfoState::Ready => {
                            if self.site_info_total == 0 {
                                rows.push((
                                    if en {
                                        "No cookies".into()
                                    } else {
                                        "Tidak ada cookie".into()
                                    },
                                    String::new(),
                                ));
                            } else {
                                rows.push((
                                    if en {
                                        format!("Cookies for this site: {}", self.site_info_total)
                                    } else {
                                        format!("Cookie situs ini: {}", self.site_info_total)
                                    },
                                    if en {
                                        "Cookie values are never shown".into()
                                    } else {
                                        "Nilai cookie tidak pernah ditampilkan".into()
                                    },
                                ));
                                for info in &self.site_info_cookies {
                                    rows.push(cookie_row(info, en));
                                }
                                if self.site_info_total > self.site_info_cookies.len() {
                                    rows.push((
                                        if en {
                                            format!(
                                                "Showing {} of {} cookies",
                                                self.site_info_cookies.len(),
                                                self.site_info_total
                                            )
                                        } else {
                                            format!(
                                                "Menampilkan {} dari {} cookie",
                                                self.site_info_cookies.len(),
                                                self.site_info_total
                                            )
                                        },
                                        String::new(),
                                    ));
                                }
                                self.site_info_delete_row = Some(rows.len());
                                rows.push(if self.site_info_confirm_delete {
                                    (
                                        if en {
                                            format!(
                                                "Click again to delete {} cookies for this site",
                                                self.site_info_total
                                            )
                                        } else {
                                            format!(
                                                "Klik lagi untuk menghapus {} cookie situs ini",
                                                self.site_info_total
                                            )
                                        },
                                        if en {
                                            "You will be signed out of this site".into()
                                        } else {
                                            "Kamu akan keluar (logout) dari situs ini".into()
                                        },
                                    )
                                } else {
                                    (
                                        if en {
                                            "Delete this site's cookies…".into()
                                        } else {
                                            "Hapus cookie situs ini…".into()
                                        },
                                        if en {
                                            "You will be signed out of this site".into()
                                        } else {
                                            "Kamu akan keluar (logout) dari situs ini".into()
                                        },
                                    )
                                });
                            }
                        }
                    }
                    (title, rows)
                }
                Panel::Permissions => {
                    // Keputusan tersimpan profil aktif,
                    // paling baru dulu. Klik baris
                    // mencabut; peta baris disimpan buat
                    // klik render ini.
                    let title = if en {
                        "Site permissions (click a row to revoke)"
                    } else {
                        "Izin situs (klik baris untuk mencabut)"
                    }
                    .into();
                    let decisions = self.store.settings.site_permissions_list();
                    let mut rows: Vec<(String, String)> = Vec::new();
                    self.perm_list_keys = Vec::new();
                    rows.push((
                        if en {
                            format!("Saved decisions for this profile: {}", decisions.len())
                        } else {
                            format!("Keputusan tersimpan profil ini: {}", decisions.len())
                        },
                        if en {
                            "Revoking applies to the next request; a camera or microphone session already running stops after the page reloads".into()
                        } else {
                            "Cabut berlaku permintaan berikutnya; sesi kamera atau mikrofon yang sedang jalan berhenti sesudah halaman dimuat ulang".into()
                        },
                    ));
                    self.perm_list_keys.push(None);
                    if decisions.is_empty() {
                        rows.push((
                            if en {
                                "No saved decisions yet".into()
                            } else {
                                "Belum ada keputusan tersimpan".into()
                            },
                            if en {
                                "Sites ask first; only \"always\" answers are saved here".into()
                            } else {
                                "Situs bertanya dulu; hanya jawaban \"selalu\" yang tersimpan di sini".into()
                            },
                        ));
                        self.perm_list_keys.push(None);
                    }
                    for (origin, kind, allowed) in decisions {
                        rows.push((
                            format!("{} · {}", kind.label(en), origin),
                            format!(
                                "{} · {}",
                                permission_decision_label(allowed, en),
                                if en { "click to revoke" } else { "klik untuk cabut" }
                            ),
                        ));
                        self.perm_list_keys.push(Some((origin, kind)));
                    }
                    (title, rows)
                }
                Panel::ReadingList => {
                    // Terbaru dulu. Baris "Cari daftar
                    // bacaan", tiga pilihan status di
                    // bawahnya, baris "Hapus saringan"
                    // selama saringan aktif, lalu tiga
                    // baris per hasil (buka/tandai/hapus,
                    // lihat click_reading_row) atau satu
                    // baris kosong. Saringan kata kunci +
                    // status hanya daftar bacaan profil
                    // aktif di memori: urutan tersimpan
                    // tidak berubah, hitungan hasil teks
                    // jujur ("{n} hasil", bukan warna saja,
                    // masukan Hathor), dan label daftar
                    // kosong beda dari hasil saringan
                    // kosong (masukan Eir). Peta posisi
                    // hasil ke indeks asli + empatan
                    // judul/alamat/waktu/status disimpan
                    // buat klik render ini. Judul kosong
                    // tampil host+path alamatnya. Judul
                    // panel jadi petunjuk kolom cari selama
                    // kolom itu jalan. Teks polos: "&"
                    // digandakan supaya DrawText tidak
                    // menjadikannya penanda mnemonik.
                    let plain = |t: &str| t.replace('&', "&&");
                    let title = match (self.reading_search_active, en) {
                        (true, true) => {
                            "Search reading list \u{b7} Type a reading title or address \u{b7} Enter Done \u{b7} Esc Clear filter".into()
                        }
                        (true, false) => {
                            "Cari daftar bacaan \u{b7} Ketik judul atau alamat bacaan \u{b7} Enter Selesai \u{b7} Esc Hapus saringan".into()
                        }
                        (false, true) => "Reading list".into(),
                        (false, false) => "Daftar bacaan".into(),
                    };
                    let refs: Vec<(&str, &str, bool)> = self
                        .store
                        .reading_list
                        .iter()
                        .map(|e| (e.title.as_str(), e.url.as_str(), e.read))
                        .collect();
                    let matched = filter_reading_list(
                        &refs,
                        &self.reading_search_query,
                        self.reading_status_filter,
                    );
                    self.reading_search_indices = matched.clone();
                    self.reading_search_keys = matched
                        .iter()
                        .map(|i| {
                            let e = &self.store.reading_list[*i];
                            (e.title.clone(), e.url.clone(), e.added_unix, e.read)
                        })
                        .collect();
                    let total = self.store.reading_list.len();
                    let unread =
                        self.store.reading_list.iter().filter(|e| !e.read).count();
                    let read_count = total - unread;
                    let filter_active = self.reading_filter_active();
                    let count = if en {
                        format!(
                            "{} {} \u{b7} {total} saved \u{b7} {unread} unread",
                            matched.len(),
                            if matched.len() == 1 { "result" } else { "results" }
                        )
                    } else {
                        format!(
                            "{} hasil \u{b7} {total} tersimpan \u{b7} {unread} belum dibaca",
                            matched.len()
                        )
                    };
                    let mut rows: Vec<(String, String)> = Vec::new();
                    rows.push((
                        if en {
                            "Search reading list".into()
                        } else {
                            "Cari daftar bacaan".into()
                        },
                        if !self.reading_search_query.trim().is_empty() {
                            format!(
                                "\u{201c}{}\u{201d} \u{b7} {count}",
                                plain(self.reading_search_query.trim())
                            )
                        } else if en {
                            format!("Type a reading title or address \u{b7} {count}")
                        } else {
                            format!("Ketik judul atau alamat bacaan \u{b7} {count}")
                        },
                    ));
                    for status in ReadingStatusFilter::ALL {
                        let active = status == self.reading_status_filter;
                        let n = match status {
                            ReadingStatusFilter::All => total,
                            ReadingStatusFilter::Unread => unread,
                            ReadingStatusFilter::Read => read_count,
                        };
                        rows.push((
                            format!(
                                "{} {} \u{b7} {n}",
                                if active { "\u{25cf}" } else { "\u{25cb}" },
                                status.label(en)
                            ),
                            if active {
                                if en {
                                    "Active choice".into()
                                } else {
                                    "Pilihan aktif".into()
                                }
                            } else if en {
                                "Click to use".into()
                            } else {
                                "Klik buat memakai".into()
                            },
                        ));
                    }
                    if filter_active {
                        rows.push((
                            if en {
                                "Clear filter".into()
                            } else {
                                "Hapus saringan".into()
                            },
                            count.clone(),
                        ));
                    }
                    if matched.is_empty() {
                        rows.push(if total == 0 {
                            (
                                if en {
                                    "Nothing saved yet".into()
                                } else {
                                    "Belum ada bacaan tersimpan".into()
                                },
                                if en {
                                    "Use Add to reading list in the menu on a page".into()
                                } else {
                                    "Pakai Tambah ke daftar bacaan di menu saat membuka halaman".into()
                                },
                            )
                        } else if !self.reading_search_query.trim().is_empty() {
                            (
                                if en {
                                    format!(
                                        "No results for \u{201c}{}\u{201d}",
                                        plain(self.reading_search_query.trim())
                                    )
                                } else {
                                    format!(
                                        "Tidak ada hasil untuk \u{201c}{}\u{201d}",
                                        plain(self.reading_search_query.trim())
                                    )
                                },
                                count,
                            )
                        } else {
                            (
                                if en {
                                    format!(
                                        "No results for status {}",
                                        self.reading_status_filter.label(en)
                                    )
                                } else {
                                    format!(
                                        "Tidak ada hasil untuk status {}",
                                        self.reading_status_filter.label(en)
                                    )
                                },
                                count,
                            )
                        });
                    }
                    for i in &matched {
                        let entry = &self.store.reading_list[*i];
                        let display_title =
                            history_display_title_with(&entry.title, &entry.url, always_punycode);
                        let status = match (entry.read, en) {
                            (true, true) => "Read",
                            (true, false) => "Sudah dibaca",
                            (false, true) => "Unread",
                            (false, false) => "Belum dibaca",
                        };
                        let date = format_unix_date(entry.added_unix as i64)
                            .map(|d| format!(" \u{b7} {d}"))
                            .unwrap_or_default();
                        rows.push((
                            plain(&display_title),
                            plain(&format!("{status}{date} \u{b7} {}", display_url_with(&entry.url, always_punycode))),
                        ));
                        rows.push((
                            if entry.read {
                                if en {
                                    "Mark as unread".into()
                                } else {
                                    "Tandai belum dibaca".into()
                                }
                            } else if en {
                                "Mark as read".into()
                            } else {
                                "Tandai sudah dibaca".into()
                            },
                            plain(&display_title),
                        ));
                        rows.push((
                            if en {
                                "Remove from reading list".into()
                            } else {
                                "Hapus dari daftar bacaan".into()
                            },
                            plain(&display_url_with(&entry.url, always_punycode)),
                        ));
                    }
                    (title, rows)
                }
                Panel::PermissionAsk => {
                    // Pertanyaan izin terdepan antrean:
                    // origin peminta persis (iframe lintas
                    // origin tampil origin-nya sendiri),
                    // lalu pilihan. Tab privat/Sekali
                    // Pakai tanpa pilihan selalu.
                    let head = self.perm_shared.borrow().pending.first().map(|p| {
                        (p.tab, p.origin.clone(), p.kind, p.normal)
                    });
                    let Some((tab_id, origin, kind, normal)) = head else {
                        return (
                            if en { "Site permission".into() } else { "Izin situs".into() },
                            Vec::new(),
                        );
                    };
                    let waiting = self.perm_shared.borrow().pending.len() - 1;
                    let title = if en {
                        "Site permission request"
                    } else {
                        "Permintaan izin situs"
                    }
                    .into();
                    let mut sub = kind.label(en);
                    // Tab peminta disebut judulnya: panel bisa
                    // muncul dari tab latar, user harus tahu
                    // siapa yang meminta.
                    if let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) {
                        let judul: String = tab.title.chars().take(60).collect();
                        if !judul.is_empty() {
                            sub.push_str(&format!(" · tab: {judul}"));
                        }
                    }
                    if !normal {
                        sub.push_str(if en {
                            " · private tab: nothing is saved"
                        } else {
                            " · tab privat: tidak ada yang disimpan"
                        });
                    }
                    if waiting > 0 {
                        sub.push_str(&if en {
                            format!(" · {waiting} more waiting")
                        } else {
                            format!(" · {waiting} lagi menunggu")
                        });
                    }
                    let mut rows = vec![
                        (origin, sub),
                        (
                            if en { "Allow once".into() } else { "Izinkan sekali".into() },
                            if en {
                                "Only this request; you will be asked again".into()
                            } else {
                                "Hanya permintaan ini; nanti ditanya lagi".into()
                            },
                        ),
                    ];
                    if normal {
                        rows.push((
                            if en { "Always allow".into() } else { "Selalu izinkan".into() },
                            if en {
                                "Saved for this profile; revoke it in Site permissions".into()
                            } else {
                                "Tersimpan buat profil ini; cabut di menu Izin situs".into()
                            },
                        ));
                    }
                    rows.push((
                        if en { "Deny".into() } else { "Tolak".into() },
                        if normal {
                            if en {
                                "Always denied for this profile; revoke it in Site permissions".into()
                            } else {
                                "Selalu ditolak buat profil ini; cabut di menu Izin situs".into()
                            }
                        } else if en {
                            "Only this request; nothing is saved".into()
                        } else {
                            "Hanya permintaan ini; tidak ada yang disimpan".into()
                        },
                    ));
                    (title, rows)
                }
                Panel::QrAddress => (
                    // Judul saja: isi panel (kartu QR,
                    // alamat bersih, peringatan) digambar
                    // native dari snap.qr_panel, bukan
                    // baris daftar; klik isi tidak navigasi.
                    if en {
                        "QR code for this tab's address".into()
                    } else {
                        "Kode QR alamat tab ini".into()
                    },
                    Vec::new(),
                ),
                Panel::None => (String::new(), Vec::new()),
            }
        }

        fn cycle_setting(&mut self, row: usize) {
            if row == 8 {
                // Ganti profil: saringan bookmark, riwayat,
                // dan daftar bacaan profil lama tidak dibawa (berlaku
                // sesudah restart, kueri memang hanya di
                // memori). Panel Info situs beserta baris
                // "Tanya dulu"-nya ikut dibatalkan; klik
                // sesudahnya tidak mencabut izin profil
                // mana pun.
                self.clear_bookmark_search();
                self.clear_history_search();
                self.clear_reading_search();
                self.clear_site_info();
            }
            let mut apply_autofill = false;
            let s = &mut self.store.settings;
            match row {
                0 => {
                    // Sakelar gelap/terang mengingat tema
                    // gelap terakhir (hitam/hutan/senja
                    // kembali persis, tidak hilang jadi
                    // malam): logic::Settings::toggle_dark_theme.
                    s.toggle_dark_theme();
                }
                1 => s.lang = if s.lang == "en" { "id".into() } else { "en".into() },
                2 => {
                    s.memory_limit_mb = match s.memory_limit_mb {
                        0..=512 => 1024,
                        513..=1024 => 1536,
                        1025..=1536 => 2048,
                        _ => 512,
                    }
                }
                3 => {
                    s.idle_sleep_minutes = match s.idle_sleep_minutes {
                        0 => 5,
                        5 => 10,
                        10 => 30,
                        _ => 0,
                    }
                }
                4 => {
                    s.sekali_pakai_minutes = match s.sekali_pakai_minutes {
                        0..=5 => 15,
                        6..=15 => 30,
                        16..=30 => 60,
                        _ => 5,
                    }
                }
                5 => {
                    const DNS: &[&str] = &["system", "google", "cloudflare", "quad9", "adguard", "opendns", "cleanbrowsing"];
                    let i = DNS.iter().position(|d| *d == s.dns).unwrap_or(0);
                    s.dns = DNS[(i + 1) % DNS.len()].into();
                }
                6 => s.search_engine = next_search_engine(&s.search_engine).into(),
                7 => {
                    s.adblock = !s.adblock;
                    self.adblock_on.set(s.adblock);
                }
                8 => {
                    // Ganti profil membatalkan konfirmasi
                    // hapus satu entri riwayat, ekspor
                    // riwayat, dan satu bookmark.
                    self.history_delete_confirm = None;
                    self.history_export_confirm = false;
                    self.bookmark_delete_confirm = None;
                    self.download_delete_confirm = None;
                    self.download_cancel_confirm = None;
                    self.download_clear_confirm = None;
                    self.download_open_confirm = None;
                    let i = PROFILES.iter().position(|p| *p == s.profile).unwrap_or(0);
                    s.profile = PROFILES[(i + 1) % PROFILES.len()].into();
                    let _ = std::fs::create_dir_all(app_dir());
                    let _ = std::fs::write(app_dir().join("profile.txt"), &s.profile);
                }
                9 => s.extensions = !s.extensions,
                10 => {
                    self.set_panel(Panel::Extensions);
                    return;
                }
                11 => {
                    s.password_autofill = !s.password_autofill;
                    apply_autofill = true;
                }
                12 => {
                    // Dua klik: klik pertama minta konfirmasi di
                    // baris yang sama, klik kedua benar-benar hapus.
                    // Riwayat profil aktif saja; bookmark dan sesi
                    // tab tidak disentuh.
                    if self.confirm_clear_history {
                        let ok = self.store.clear_history().is_some();
                        self.note_save(ok);
                        self.confirm_clear_history = false;
                    } else {
                        self.confirm_clear_history = true;
                    }
                    self.confirm_clear_site_data = false;
                    return;
                }
                13 => {
                    // Dua klik seperti hapus riwayat. WebView2
                    // bersama (tab normal/privat) dibersihkan lewat
                    // webview hidup pertama; tab Sekali Pakai punya
                    // folder sendiri dan tidak ikut. Kalau belum ada
                    // webview hidup (beranda native saja), tandai
                    // dulu dan jalankan sebelum tab situs pertama
                    // dimuat, jangan klaim sudah terhapus.
                    if self.confirm_clear_site_data {
                        self.confirm_clear_site_data = false;
                        let hidup = self.tabs.iter().find(|t| {
                            t.kind != Kind::SekaliPakai && t.view.is_some()
                        });
                        match hidup {
                            Some(tab) => {
                                if let Some(view) = &tab.view {
                                    let _ = view.clear_all_browsing_data();
                                }
                                let _ = self.store.take_clear_site_data_pending();
                            }
                            None => self.store.mark_clear_site_data_pending(),
                        }
                    } else {
                        self.confirm_clear_site_data = true;
                    }
                    self.confirm_clear_history = false;
                    return;
                }
                // Baris terakhir panel Pengaturan: sakelar
                // selalu-punycode. Hanya tampilan permukaan
                // baca yang berubah pada sync berikutnya,
                // termasuk tab privat; alamat tersimpan dan
                // yang dibuka tetap kanonis xn--.
                14 => s.always_punycode = !s.always_punycode,
                15 => {
                    s.theme = next_theme(s.theme_id()).into();
                }
                16 => {
                    // Wallpaper: ada -> hapus kembali ke
                    // langit; kosong -> dialog pilih gambar,
                    // disalin ke folder profil supaya tetap
                    // ada walau berkas asal dipindah.
                    if !s.wallpaper.is_empty() {
                        let old = std::mem::take(&mut s.wallpaper);
                        // Hanya salinan wallpaper di folder
                        // profil aktif yang boleh dihapus:
                        // path sembarang dari settings edit
                        // tangan cukup dibersihkan dari
                        // settings, berkasnya tidak disentuh.
                        if wallpaper_path_allowed(
                            &old,
                            &profile_store_dir().to_string_lossy(),
                        ) {
                            let _ = std::fs::remove_file(&old);
                        }
                    } else {
                        self.wallpaper_dialog();
                        return;
                    }
                }
                _ => return,
            }
            self.confirm_clear_history = false;
            self.confirm_clear_site_data = false;
            self.store.settings = self.store.settings.clone().sanitized();
            self.save_settings();
            if apply_autofill {
                // Berlaku langsung ke semua webview hidup tanpa
                // reload dan tanpa proses baru: tab normal ikut
                // sakelar (mematikan menghentikan isi otomatis
                // tab lama juga), privat/Sekali Pakai dipaksa
                // mati. Tab tidur tidak dibangunkan; bangunnya
                // lewat make_view membaca nilai terbaru.
                let setting = self.store.settings.password_autofill;
                for tab in &self.tabs {
                    if let Some(view) = &tab.view {
                        apply_password_autofill(
                            view,
                            password_autofill_enabled(setting, tab.kind.as_str()),
                        );
                    }
                }
            }
        }

        fn sync(&mut self) {
            // Konfirmasi hapus bookmark lewat beberapa
            // detik batal sendiri sebelum panel digambar.
            self.expire_bookmark_delete_confirm();
            self.expire_download_confirms();
            self.check_pdf_job();
            self.check_screenshot_job();
            // Keadaan unduhan dibaca segar dari operation-nya
            // sebelum panel/pill digambar (tick 1 detik).
            self.refresh_downloads();
            let now = now_unix();
            // panel_rows &mut (peta baris cari tab), jadi
            // sebelum meminjam tab aktif buat snapshot.
            let (panel_title, panel_rows) = self.panel_rows();
            let active_tab = self.tabs.get(self.active);
            let groups_now: Vec<Option<String>> =
                self.tabs.iter().map(|t| t.group.clone()).collect();
            let tampil = visible_tab_indices(&groups_now, &self.collapsed_groups);
            let active_tampil = tampil
                .iter()
                .position(|i| *i == self.active)
                .unwrap_or(0);
            // Ikon keamanan bilah alamat dari klasifikasi
            // yang sama dengan panel Info situs; tab tanpa
            // webview hidup (beranda/tidur/crash belum
            // pulih) tidak diklaim terenkripsi.
            let security = match active_tab {
                Some(tab) if tab.view.is_some() => address_security_icon(
                    classify_site_security(
                        &tab.url,
                        self.cert_error_for(tab.id, &tab.url),
                    ),
                )
                .to_string(),
                _ => "none".to_string(),
            };
            let snap = Snap {
                tabs: tampil
                    .iter()
                    .map(|i| {
                        let t = &self.tabs[*i];
                        TabSnap {
                        real_index: *i,
                        collapsed_count: t.group.as_ref().and_then(|g| {
                            self.collapsed_groups
                                .contains(g)
                                .then(|| group_member_count(&groups_now, g))
                        }),
                        title: tab_display_title(&t.title, &t.url, self.store.settings.always_punycode),
                        kind: t.kind.as_str().to_string(),
                        sleeping: t.view.is_none() && t.url != HOME_URL && !t.crashed,
                        loading: t.loading,
                        crashed: t.crashed,
                        left_secs: if t.kind == Kind::SekaliPakai {
                            Some(sekali_pakai_remaining_secs(
                                t.created,
                                now,
                                t.sekali_minutes,
                            ))
                        } else {
                            None
                        },
                        pinned: t.pinned,
                        muted: t.muted,
                        favicon: t.favicon.clone(),
                        favicon_letter: neutral_favicon_letter(&t.title, &t.url),
                        group: t.group.clone(),
                        groupable: can_group_tab(t.kind.as_str(), &t.url, t.pinned),
                        }
                    })
                    .collect(),
                active: active_tampil,
                active_id: active_tab.map(|t| t.id).unwrap_or(0),
                url: active_tab.map(|t| address_bar_text(&t.url, self.store.settings.always_punycode)).unwrap_or_default(),
                security,
                ram_mb: self.ram,
                ram_limit_mb: self.store.settings.memory_limit_mb,
                dark: self.store.settings.dark,
                theme: self.store.settings.theme_id().to_string(),
                // Hanya salinan di folder profil aktif
                // yang diteruskan ke lukisan beranda; path
                // sembarang dari settings tidak dibaca.
                wallpaper: if wallpaper_path_allowed(
                    &self.store.settings.wallpaper,
                    &profile_store_dir().to_string_lossy(),
                ) {
                    self.store.settings.wallpaper.clone()
                } else {
                    String::new()
                },
                lang_en: self.store.settings.lang == "en",
                profile: self.profile.clone(),
                bookmarked: active_tab.map(|t| self.store.is_bookmarked(&t.url)).unwrap_or(false),
                home_active: active_tab.map(|t| t.url == HOME_URL).unwrap_or(true),
                loading: active_tab.map(|t| t.loading).unwrap_or(false),
                crashed_active: active_tab.map(|t| t.crashed && t.view.is_none()).unwrap_or(false),
                sleeping_tabs: self
                    .tabs
                    .iter()
                    .filter(|t| t.view.is_none() && t.url != HOME_URL && !t.crashed)
                    .count(),
                panel: self.panel,
                panel_title,
                panel_rows,
                // Peta daftar isi buat penanda aktif native:
                // (baris daftar isi, baris heading tujuan),
                // hanya selama panel mode baca terbuka.
                reader_toc_targets: if self.panel == Panel::Reader {
                    self.reader_toc_rows
                        .iter()
                        .filter_map(|(row, target)| {
                            target.map(|target| (*row, target))
                        })
                        .collect()
                } else {
                    Vec::new()
                },
                // Tombol Salin dan Simpan teks kepala panel
                // mode baca hanya saat artikelnya benar-
                // benar tampil; keadaan membaca/tidak
                // tersedia tidak menjanjikan isi.
                reader_text_actions: self.panel == Panel::Reader
                    && !self.reader_unavailable
                    && self.reader_doc.is_some(),
                panel_highlight: if self.panel == Panel::Tabs {
                    tab_search_highlight_row(
                        &self.tab_search_ids,
                        self.tab_search_highlight,
                    )
                } else {
                    None
                },
                downloads_active: self.downloads.iter().filter(|d| d.state == "jalan").count(),
                scale: self.scale,
                // Saran hanya buat tab normal yang sama dengan
                // yang mengetik dan tanpa panel terbuka; jalur
                // tab baru duplikat/tempel/sumber yang tidak
                // lewat activate ikut tertahan penjaga id ini.
                reading_add: self.reading_add_state().to_string(),
                history_export_armed: self.history_export_confirm
                    && self.panel == Panel::History,
                pdf_save: self.pdf_save_state_active().to_string(),
                screenshot_save: self.screenshot_save_state_active().to_string(),
                open_private: self.open_private_state_active().to_string(),
                open_disposable: self.open_disposable_state_active().to_string(),
                copy_title_address: self.copy_title_address_state_active().to_string(),
                copy_clean_address: self.copy_clean_address_state_active().to_string(),
                reader_menu: self.reader_menu_state_active().to_string(),
                pip_menu: self.pip_menu_state_active().to_string(),
                site_info_menu: self.site_info_menu_state_active().to_string(),
                qr_menu: self.qr_menu_state_active().to_string(),
                copy_markdown_link: self.copy_markdown_link_state_active().to_string(),
                copy_all_markdown_links: self.copy_all_markdown_links_state().to_string(),
                qr_panel: if self.panel == Panel::QrAddress {
                    self.qr_code.clone().map(|code| QrSnap {
                        address: self.qr_address.clone(),
                        code,
                    })
                } else {
                    None
                },
                closed_group: self
                    .closed_groups
                    .last()
                    .map(|g| format!("{}\t{}", g.name, g.tabs.len()))
                    .unwrap_or_default(),
                // Penanda nama pengguna mirip domain
                // dihitung di memori dari URL tab aktif
                // tiap sync, jenis tab apa pun termasuk
                // privat, sekali pakai, dan tidur yang
                // sedang aktif (skadi); tidak disimpan
                // dan data lama tidak diubah (pangu).
                address_warning: active_tab
                    .and_then(|t| deceptive_username_host(&t.url))
                    .map(|host| {
                        deceptive_username_warning_label(
                            &host,
                            self.store.settings.lang == "en",
                        )
                    })
                    .unwrap_or_default(),
                suggestions: match active_tab {
                    Some(tab)
                        if tab.kind == Kind::Normal
                            && self.panel == Panel::None
                            && self.suggestions_tab == Some(tab.id) =>
                    {
                        self.suggestions.clone()
                    }
                    _ => Vec::new(),
                },
            };
            native::sync(self.hwnd, snap);
        }


        fn toggle_extension_row(&mut self, row: usize) {
            if row == 0 {
                self.store.settings.extensions = !self.store.settings.extensions;
            } else if let Some(info) = scan_extensions().get(row - 1) {
                let d = &mut self.store.settings.disabled_extensions;
                if let Some(pos) = d.iter().position(|x| x == &info.folder) {
                    d.remove(pos);
                } else {
                    d.push(info.folder.clone());
                }
            } else {
                return;
            }
            self.store.settings = self.store.settings.clone().sanitized();
            self.save_settings();
        }

        /// Validasi gambar wallpaper: ukuran berkas
        /// dicek dari metadata sebelum dibaca (dan
        /// bacanya dibatasi), format dari magic bytes
        /// (PNG/JPG/BMP saja, ekstensi nama tidak
        /// dipercaya), lalu decode dipaksa penuh lewat
        /// decoder yang sama dengan lukisan beranda
        /// (native::decode_image_owned menggambar ulang
        /// ke bitmap milik sendiri) supaya berkas
        /// terpotong yang headernya saja utuh ditolak di
        /// sini, bukan gagal diam-diam di beranda.
        /// Hasil (ekstensi format asli, byte tervalidasi)
        /// buat nama dan isi salinan — yang disalin byte
        /// yang sama dengan yang divalidasi, bukan berkas
        /// yang dibaca ulang sesudahnya. None = toast
        /// jujur, settings tidak menyimpan path gambar
        /// yang tidak tampil.
        fn validate_wallpaper_image(
            path: &Path,
        ) -> Option<(&'static str, Vec<u8>)> {
            use std::io::Read;
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            if size == 0 || size > 12 * 1024 * 1024 {
                return None;
            }
            let mut bytes = Vec::with_capacity(size as usize);
            let file = std::fs::File::open(path).ok()?;
            file.take(12 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > 12 * 1024 * 1024 {
                return None;
            }
            let ext = wallpaper_format_from_magic(&bytes)?;
            let (ptr, iw, ih) =
                unsafe { native::decode_image_owned(&bytes) };
            if ptr == 0 {
                return None;
            }
            unsafe { native::dispose_image(ptr) };
            if iw == 0 || ih == 0 {
                return None;
            }
            Some((ext, bytes))
        }

        fn wallpaper_dialog(&mut self) {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Controls::Dialogs::{
                GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            };
            let en = self.store.settings.lang == "en";
            let mut file = [0u16; 1024];
            let filter: Vec<u16> =
                "Gambar\0*.png;*.jpg;*.jpeg;*.bmp\0\0".encode_utf16().collect();
            let title: Vec<u16> = std::ffi::OsStr::new(if en {
                "Choose a home wallpaper image"
            } else {
                "Pilih gambar wallpaper beranda"
            })
            .encode_wide()
            .chain([0])
            .collect();
            let picked = unsafe {
                let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                ofn.hwndOwner = self.hwnd as _;
                ofn.lpstrFilter = filter.as_ptr();
                ofn.lpstrFile = file.as_mut_ptr();
                ofn.nMaxFile = file.len() as u32;
                ofn.lpstrTitle = title.as_ptr();
                ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
                if GetOpenFileNameW(&mut ofn) != 0 {
                    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
                    Some(PathBuf::from(String::from_utf16_lossy(&file[..end])))
                } else {
                    None
                }
            };
            let Some(src) = picked else { return };
            let size = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
            if size == 0 || size > 12 * 1024 * 1024 {
                native::show_toast(self.hwnd, if en {
                    "Wallpaper too large (max 12 MB)"
                } else {
                    "Wallpaper terlalu besar (maks 12 MB)"
                });
                return;
            }
            let Some((ext, bytes)) =
                Self::validate_wallpaper_image(&src)
            else {
                native::show_toast(self.hwnd, if en {
                    "That image cannot be used as wallpaper (PNG/JPG/BMP, max 24 megapixels)"
                } else {
                    "Gambar itu tidak bisa jadi wallpaper (PNG/JPG/BMP, maks 24 megapiksel)"
                });
                return;
            };
            // Ekstensi salinan dari format asli (magic
            // bytes), folder profil aktif yang terkunci
            // sejak mulai, bukan profil tujuan restart.
            let dir = profile_store_dir();
            let _ = std::fs::create_dir_all(&dir);
            let dst = dir.join(format!("wallpaper.{ext}"));
            // Salin ke berkas sementara dulu, ganti yang
            // lama hanya sesudah salinan utuh.
            let tmp = dir.join("wallpaper.tmp");
            if std::fs::write(&tmp, &bytes).is_err()
                || std::fs::rename(&tmp, &dst).is_err()
            {
                let _ = std::fs::remove_file(&tmp);
                native::show_toast(self.hwnd, if en {
                    "Could not copy the wallpaper image"
                } else {
                    "Gambar wallpaper gagal disalin"
                });
                return;
            }
            // Salinan format lama tidak ditinggalkan:
            // hanya satu wallpaper.* hidup di profil ini.
            for old_ext in ["png", "jpg", "jpeg", "bmp"] {
                if old_ext != ext {
                    let _ = std::fs::remove_file(
                        dir.join(format!("wallpaper.{old_ext}")),
                    );
                }
            }
            self.store.settings.wallpaper = dst.to_string_lossy().into_owned();
            self.store.settings = self.store.settings.clone().sanitized();
            self.save_settings();
        }

        fn install_extension_dialog(&mut self) {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Controls::Dialogs::{
                GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            };
            let mut file = [0u16; 1024];
            let filter: Vec<u16> = "manifest.json\0manifest.json\0\0".encode_utf16().collect();
            let title: Vec<u16> = std::ffi::OsStr::new("Pasang ekstensi: pilih manifest.json di foldernya")
                .encode_wide()
                .chain([0])
                .collect();
            unsafe {
                let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                ofn.hwndOwner = self.hwnd as _;
                ofn.lpstrFilter = filter.as_ptr();
                ofn.lpstrFile = file.as_mut_ptr();
                ofn.nMaxFile = file.len() as u32;
                ofn.lpstrTitle = title.as_ptr();
                ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
                if GetOpenFileNameW(&mut ofn) != 0 {
                    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
                    let path = PathBuf::from(String::from_utf16_lossy(&file[..end]));
                    if let Some(src) = path.parent() {
                        let _ = install_extension_folder(src);
                    }
                }
            }
        }

        fn import_bookmarks_dialog(&mut self) {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Controls::Dialogs::{
                GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            };
            let mut file = [0u16; 1024];
            let filter: Vec<u16> = "HTML\0*.html;*.htm\0\0".encode_utf16().collect();
            let title: Vec<u16> = std::ffi::OsStr::new("Impor bookmark")
                .encode_wide()
                .chain([0])
                .collect();
            unsafe {
                let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                ofn.hwndOwner = self.hwnd as _;
                ofn.lpstrFilter = filter.as_ptr();
                ofn.lpstrFile = file.as_mut_ptr();
                ofn.nMaxFile = file.len() as u32;
                ofn.lpstrTitle = title.as_ptr();
                ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
                if GetOpenFileNameW(&mut ofn) != 0 {
                    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
                    let path = String::from_utf16_lossy(&file[..end]);
                    if let Ok(html) = std::fs::read_to_string(&path) {
                        if html.len() <= 4_000_000 {
                            self.store.import_bookmarks(&html);
                        }
                    }
                }
            }
        }
        fn export_bookmarks_dialog(&mut self) {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Controls::Dialogs::{
                GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            };
            let mut file = [0u16; 1024];
            for (i, c) in "hampa-bookmarks.html".encode_utf16().enumerate() {
                file[i] = c;
            }
            let filter: Vec<u16> = "HTML\0*.html;*.htm\0\0".encode_utf16().collect();
            let title: Vec<u16> = std::ffi::OsStr::new("Ekspor bookmark")
                .encode_wide()
                .chain([0])
                .collect();
            unsafe {
                let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                ofn.hwndOwner = self.hwnd as _;
                ofn.lpstrFilter = filter.as_ptr();
                ofn.lpstrFile = file.as_mut_ptr();
                ofn.nMaxFile = file.len() as u32;
                ofn.lpstrTitle = title.as_ptr();
                ofn.Flags = OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT;
                if GetSaveFileNameW(&mut ofn) != 0 {
                    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
                    let path = String::from_utf16_lossy(&file[..end]);
                    let _ = std::fs::write(&path, self.store.export_bookmarks());
                }
            }
        }

        /// Klik tombol "Ekspor riwayat" panel Riwayat,
        /// dua klik konfirmasi pola hapus satu entri
        /// (masukan Surtur), tanpa shortcut baru. Klik
        /// pertama hanya mempersenjatai: label tombol
        /// jadi peringatan berkas tidak terenkripsi
        /// berisi alamat lengkap riwayat profil aktif
        /// saja (tab privat/sekali pakai tidak pernah
        /// masuk riwayat, profil lain tidak ikut;
        /// masukan Baldur). Klik kedua mengambil
        /// snapshot riwayat tersimpan profil aktif dari
        /// memori (nol renderer/proses/fetch baru;
        /// masukan Hel), membuka dialog simpan bernama
        /// bawaan hampa-riwayat-YYYYMMDD-HHmmss.html
        /// waktu lokal (masukan Maat), lalu menulis
        /// atomik lewat berkas sementara: dialog
        /// dibatalkan tidak menulis apa pun, gagal
        /// tulis jujur gagal dan berkas lama yang mau
        /// ditimpa tetap utuh, sukses menyebut jumlah
        /// entri. Saringan panel tidak mengubah isi
        /// ekspor. Riwayat kosong jujur kosong, tidak
        /// ada konfirmasi dan tidak ada dialog.
        fn export_history_click(&mut self) {
            let en = self.store.settings.lang == "en";
            if self.store.history.is_empty() {
                self.history_export_confirm = false;
                native::show_toast(
                    self.hwnd,
                    if en { "No history yet." } else { "Belum ada riwayat." },
                );
                return;
            }
            if !self.history_export_confirm {
                self.history_export_confirm = true;
                self.history_delete_confirm = None;
                self.clear_suggestions();
                return;
            }
            self.history_export_confirm = false;
            let (html, count) = self.store.export_history();
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::System::SystemInformation::GetLocalTime;
            use windows_sys::Win32::UI::Controls::Dialogs::{
                GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            };
            let mut now: windows_sys::Win32::Foundation::SYSTEMTIME =
                unsafe { std::mem::zeroed() };
            unsafe { GetLocalTime(&mut now) };
            let default_name = history_export_filename(
                now.wYear as u32,
                now.wMonth as u32,
                now.wDay as u32,
                now.wHour as u32,
                now.wMinute as u32,
                now.wSecond as u32,
            );
            let mut file = [0u16; 1024];
            for (i, c) in default_name.encode_utf16().enumerate() {
                file[i] = c;
            }
            let filter: Vec<u16> = "HTML\0*.html;*.htm\0\0".encode_utf16().collect();
            let title: Vec<u16> = std::ffi::OsStr::new(if en {
                "Export history"
            } else {
                "Ekspor riwayat"
            })
            .encode_wide()
            .chain([0])
            .collect();
            let def_ext: Vec<u16> = "html\0".encode_utf16().collect();
            let chosen = unsafe {
                let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                ofn.hwndOwner = self.hwnd as _;
                ofn.lpstrFilter = filter.as_ptr();
                ofn.lpstrFile = file.as_mut_ptr();
                ofn.nMaxFile = file.len() as u32;
                ofn.lpstrTitle = title.as_ptr();
                ofn.lpstrDefExt = def_ext.as_ptr();
                ofn.Flags = OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT;
                if GetSaveFileNameW(&mut ofn) != 0 {
                    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
                    Some(PathBuf::from(String::from_utf16_lossy(&file[..end])))
                } else {
                    None
                }
            };
            let Some(path) = chosen else {
                // Batal di dialog: tidak ada yang ditulis.
                native::show_toast(
                    self.hwnd,
                    if en {
                        "History export cancelled."
                    } else {
                        "Ekspor riwayat dibatalkan."
                    },
                );
                return;
            };
            if write_export_file(&path, &html) {
                let toast = if en {
                    format!(
                        "History exported: {} {}.",
                        format_grouped_count(count, en),
                        if count == 1 { "entry" } else { "entries" }
                    )
                } else {
                    format!(
                        "Riwayat diekspor: {} entri.",
                        format_grouped_count(count, en)
                    )
                };
                native::show_toast(self.hwnd, &toast);
            } else {
                native::show_toast(
                    self.hwnd,
                    if en {
                        "Failed to export history."
                    } else {
                        "Gagal mengekspor riwayat."
                    },
                );
            }
        }

        /// Klik tombol "Salin" kepala panel mode baca:
        /// artikel yang sedang tampil disalin ke
        /// clipboard Windows lewat jalur in-process yang
        /// sama dengan salin alamat, dari blok yang sudah
        /// ada di memori panel saja, nol proses/renderer/
        /// fetch baru. Formatnya sama persis berkas .txt
        /// tanpa baris tanggal simpan, CRLF tanpa BOM.
        /// Tab privat dan sekali pakai boleh menyalin
        /// atas klik eksplisit ini, dengan flag privat
        /// yang sama seperti salin alamat supaya isi
        /// tidak masuk riwayat/cloud clipboard; isi tidak
        /// dicatat ke riwayat, sesi, log, atau disk.
        /// Artikel kosong dan isi di atas batas 4 MiB
        /// ditolak jujur tanpa menimpa clipboard lama,
        /// gagal clipboard juga bunyi jujur, dan toast
        /// "Artikel tersalin" hanya sesudah clipboard
        /// benar-benar tertulis. Panel tetap terbuka apa
        /// pun hasilnya.
        fn copy_reader_text(&mut self) {
            let en = self.store.settings.lang == "en";
            if self.panel != Panel::Reader || self.reader_unavailable {
                return;
            }
            let Some(doc) = &self.reader_doc else {
                native::show_toast(
                    self.hwnd,
                    &reader_copy_status_label(en, "empty"),
                );
                return;
            };
            match reader_article_clipboard_text(doc, &self.reader_url, en) {
                ReaderCopyText::Empty => native::show_toast(
                    self.hwnd,
                    &reader_copy_status_label(en, "empty"),
                ),
                ReaderCopyText::TooLarge => native::show_toast(
                    self.hwnd,
                    &reader_copy_status_label(en, "toolarge"),
                ),
                ReaderCopyText::Text(text) => {
                    let outcome = if native::copy_to_clipboard(
                        self.hwnd,
                        &text,
                        self.active_is_private(),
                    ) {
                        "copied"
                    } else {
                        "failed"
                    };
                    native::show_toast(
                        self.hwnd,
                        &reader_copy_status_label(en, outcome),
                    );
                }
            }
        }

        /// Klik tombol "Simpan teks" kepala panel mode
        /// baca: artikel yang sedang tampil disimpan
        /// sebagai berkas teks .txt lewat dialog simpan
        /// native pola ekspor bookmark/riwayat, dari blok
        /// yang sudah ada di memori panel saja, nol
        /// proses/renderer/fetch baru. Nama bawaan dari
        /// judul yang disanitasi, ekstensi .txt dipaksa
        /// sekali, isi UTF-8 BOM + CRLF buat Notepad.
        /// Batal dialog bukan error dan tidak menulis
        /// apa pun, artikel kosong tidak dibuatkan
        /// berkas, gagal tulis jujur gagal lewat tulis
        /// atomik berkas sementara (berkas lama yang mau
        /// ditimpa tetap utuh), sukses menyebut nama
        /// berkasnya. Panel tetap terbuka apa pun
        /// hasilnya; tidak ada jejak di riwayat/unduhan/
        /// sesi/log selain berkas pilihan user sendiri,
        /// termasuk tab privat/sekali pakai yang hanya
        /// menyimpan atas klik eksplisit ini.
        fn save_reader_text_dialog(&mut self) {
            let en = self.store.settings.lang == "en";
            if self.panel != Panel::Reader || self.reader_unavailable {
                return;
            }
            let Some(doc) = &self.reader_doc else {
                native::show_toast(
                    self.hwnd,
                    &reader_text_status_label(en, "empty", ""),
                );
                return;
            };
            use windows_sys::Win32::System::SystemInformation::GetLocalTime;
            let mut now: windows_sys::Win32::Foundation::SYSTEMTIME =
                unsafe { std::mem::zeroed() };
            unsafe { GetLocalTime(&mut now) };
            let saved_label = reader_saved_label(
                now.wYear as u32,
                now.wMonth as u32,
                now.wDay as u32,
                now.wHour as u32,
                now.wMinute as u32,
                en,
            );
            let Some(text) =
                reader_article_text(doc, &self.reader_url, &saved_label, en)
            else {
                native::show_toast(
                    self.hwnd,
                    &reader_text_status_label(en, "empty", ""),
                );
                return;
            };
            let content = reader_text_file_content(&text);
            let default_name = reader_text_file_name(&doc.title, en);
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Controls::Dialogs::{
                GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
                OPENFILENAMEW,
            };
            let mut file = [0u16; 1024];
            for (i, c) in default_name.encode_utf16().enumerate() {
                file[i] = c;
            }
            let filter: Vec<u16> =
                "Text\0*.txt\0\0".encode_utf16().collect();
            let title: Vec<u16> = std::ffi::OsStr::new(if en {
                "Save article as text"
            } else {
                "Simpan artikel sebagai teks"
            })
            .encode_wide()
            .chain([0])
            .collect();
            let def_ext: Vec<u16> = "txt\0".encode_utf16().collect();
            let chosen = unsafe {
                let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                ofn.hwndOwner = self.hwnd as _;
                ofn.lpstrFilter = filter.as_ptr();
                ofn.lpstrFile = file.as_mut_ptr();
                ofn.nMaxFile = file.len() as u32;
                ofn.lpstrTitle = title.as_ptr();
                ofn.lpstrDefExt = def_ext.as_ptr();
                ofn.Flags = OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT;
                if GetSaveFileNameW(&mut ofn) != 0 {
                    let end =
                        file.iter().position(|c| *c == 0).unwrap_or(file.len());
                    Some(String::from_utf16_lossy(&file[..end]))
                } else {
                    None
                }
            };
            let Some(path) = chosen else {
                native::show_toast(
                    self.hwnd,
                    &reader_text_status_label(en, "cancelled", ""),
                );
                return;
            };
            let path = PathBuf::from(reader_text_force_extension(&path));
            if write_export_file(&path, &content) {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                native::show_toast(
                    self.hwnd,
                    &reader_text_status_label(en, "saved", &name),
                );
            } else {
                native::show_toast(
                    self.hwnd,
                    &reader_text_status_label(en, "failed", ""),
                );
            }
        }
    }


    /// Semua ekstensi terpasang, urut nama folder. Manifest rusak
    /// tetap tampil di panel dengan alasannya, tidak dimuat.
    fn scan_extensions() -> Vec<ExtensionInfo> {
        let root = app_dir().join("extensions");
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&root) {
            for e in rd.flatten() {
                let d = e.path();
                let manifest = d.join("manifest.json");
                if d.is_dir() && manifest.exists() {
                    let folder = e.file_name().to_string_lossy().into_owned();
                    let json = std::fs::read_to_string(&manifest).unwrap_or_default();
                    out.push(parse_extension_manifest(&folder, &json));
                }
            }
        }
        out.sort_by(|a, b| a.folder.cmp(&b.folder));
        out
    }

    /// Salin folder ekstensi pilihan pengguna ke folder extensions.
    /// Batas 2.000 file / 64 MB, symlink dilewati, folder tujuan
    /// yang sudah ada tidak ditimpa diam-diam: nama diberi akhiran.
    fn install_extension_folder(src: &std::path::Path) -> std::io::Result<PathBuf> {
        let root = app_dir().join("extensions");
        std::fs::create_dir_all(&root)?;
        if src.starts_with(&root) {
            return Ok(src.to_path_buf());
        }
        let base = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "extension".into());
        let mut dest = root.join(&base);
        let mut n = 2;
        while dest.exists() {
            dest = root.join(format!("{base}-{n}"));
            n += 1;
        }
        let mut budget = (2000usize, 64u64 * 1024 * 1024);
        copy_dir_limited(src, &dest, &mut budget)?;
        Ok(dest)
    }

    fn copy_dir_limited(
        src: &std::path::Path,
        dest: &std::path::Path,
        budget: &mut (usize, u64),
    ) -> std::io::Result<()> {
        std::fs::create_dir_all(dest)?;
        for e in std::fs::read_dir(src)?.flatten() {
            let ft = e.file_type()?;
            if ft.is_symlink() {
                continue;
            }
            let to = dest.join(e.file_name());
            if ft.is_dir() {
                copy_dir_limited(&e.path(), &to, budget)?;
            } else if ft.is_file() {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                if budget.0 == 0 || size > budget.1 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "extension folder too large",
                    ));
                }
                budget.0 -= 1;
                budget.1 -= size;
                std::fs::copy(e.path(), &to)?;
            }
        }
        Ok(())
    }

    pub fn run() {
        std::panic::set_hook(Box::new(|info| {
            // Append, jangan timpa log crash sebelumnya.
            // Hanya lokasi: payload panic bisa memuat URL
            // utuh/query/token dari alamat tab privat.
            match info.location() {
                Some(loc) => append_debug_log(&format!(
                    "panic di {}:{}:{}",
                    loc.file(),
                    loc.line(),
                    loc.column()
                )),
                None => append_debug_log("panic tanpa lokasi"),
            }
        }));
        // Single-instance per profil sebelum menyentuh
        // store/penanda: instans kedua meneruskan URL
        // startup ke jendela pertama lalu keluar, tidak
        // saling menimpa sesi/bookmark/riwayat.
        let profile = profile_name();
        if !native::acquire_single_instance(&profile) {
            let url = startup_url(std::env::args()).unwrap_or_default();
            native::forward_to_existing(&profile, &url);
            return;
        }
        // Folder yatim tab sekali pakai dibersihkan sebelum
        // sesi dipulihkan dan sebelum tab apa pun dibuat.
        sweep_orphan_disposable_folders();
        let store = Store::load(profile_store_dir());
        let adblock_awal = store.settings.adblock;
        let adblock_exceptions_awal = store.settings.adblock_exceptions_list();
        let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
        let proxy = event_loop.create_proxy();
        let window = match WindowBuilder::new()
            .with_title("Hampa")
            .with_inner_size(LogicalSize::new(1280.0, 820.0))
            .build(&event_loop)
        {
            Ok(w) => w,
            Err(e) => {
                eprintln!("gagal buat jendela: {e}");
                // Sesi belum sempat jalan: jangan tinggalkan
                // penanda run yang jadi crash palsu berikutnya.
                store.mark_clean_shutdown();
                return;
            }
        };
        let size = window.inner_size();
        let scale = window.scale_factor();
        let (mut win_w, mut win_h) = (size.width as f64 / scale, size.height as f64 / scale);
        let hwnd = window.hwnd();
        native::set_window_icon(hwnd);

        // UI native dipasang sebelum tab apa pun: tidak ada WebView2
        // yang dibuat sampai situs pertama dibuka.
        let wake_proxy = proxy.clone();
        native::install_single_instance_window(&profile);
        native::install(
            hwnd,
            scale,
            Box::new(move || {
                let _ = wake_proxy.send_event(UserEvent::Wake);
            }),
        );

        let perm_decisions = store.settings.site_permissions_list();
        let mut app = App {
            started_at: Instant::now(),
            store,
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            panel: Panel::None,
            confirm_clear_history: false,
            save_fail_notified: false,
            adblock_on: std::rc::Rc::new(std::cell::Cell::new(adblock_awal)),
            adblock_exceptions: std::rc::Rc::new(std::cell::RefCell::new(
                adblock_exceptions_awal,
            )),
            session_browser: None,
            confirm_clear_site_data: false,
            extensions_loaded: false,
            ram: 0,
            downloads: Vec::new(),
            download_ops: Default::default(),
            download_reserved: Default::default(),
            closed: Vec::new(),
            closed_groups: Vec::new(),
            collapsed_groups: Vec::new(),
            last_new_window_child: None,
            suggestions: Vec::new(),
            suggestions_tab: None,
            tab_search_query: String::new(),
            tab_search_indices: Vec::new(),
            tab_search_ids: Vec::new(),
            tab_search_highlight: None,
            reader_doc: None,
            reader_tab: None,
            reader_url: String::new(),
            reader_pending: None,
            reader_unavailable: false,
            reader_reason: ReaderUnavailable::NoArticle,
            reader_seq: 0,
            ipc_tokens: Vec::new(),
            last_gesture: None,
            source_save_pending: Vec::new(),
            background_opens: Vec::new(),
            crash_recoveries: Vec::new(),
            reader_link_rows: Vec::new(),
            reader_toc_rows: Vec::new(),
            reader_toc_open: None,
            reader_note_rows: Vec::new(),
            reader_block_rows: Vec::new(),
            reader_note_return: None,
            reader_fold_rows: Vec::new(),
            reader_fold_overrides: Vec::new(),
            pip_tab: None,
            layout_cache: Default::default(),
            pip_token: 0,
            pip_url: String::new(),
            pip_pending: None,
            pip_seq: 0,
            site_info_tab: None,
            site_info_url: String::new(),
            site_info_pending: None,
            site_info_state: SiteInfoState::Unavailable,
            site_info_cookies: Vec::new(),
            site_info_total: 0,
            site_info_keys: Vec::new(),
            site_info_confirm_delete: false,
            site_info_delete_row: None,
            site_info_seq: 0,
            site_info_kind: Kind::Normal,
            site_info_perm_rows: Vec::new(),
            site_info_revoke_all_row: None,
            site_info_copy_host_row: None,
            site_info_copy_origin_row: None,
            site_info_copy_full_address_row: None,
            site_info_copy_clean_address_row: None,
            site_info_revoked: Vec::new(),
            site_info_adblock_row: None,
            qr_tab: None,
            qr_address: String::new(),
            qr_code: None,
            cert_errors: Vec::new(),
            perm_shared: std::rc::Rc::new(std::cell::RefCell::new(
                PermissionSharedInner {
                    decisions: perm_decisions,
                    pending: Vec::new(),
                    next_token: 0,
                },
            )),
            perm_list_keys: Vec::new(),
            pdf_job: None,
            pdf_seq: 0,
            screenshot_job: None,
            screenshot_seq: 0,
            bookmark_edit: None,
            bookmark_search_query: String::new(),
            bookmark_search_active: false,
            bookmark_search_indices: Vec::new(),
            bookmark_search_keys: Vec::new(),
            history_search_query: String::new(),
            history_search_active: false,
            history_search_indices: Vec::new(),
            history_search_keys: Vec::new(),
            history_continue_indices: Vec::new(),
            history_continue_keys: Vec::new(),
            reading_search_query: String::new(),
            reading_search_active: false,
            reading_status_filter: ReadingStatusFilter::All,
            reading_search_indices: Vec::new(),
            reading_search_keys: Vec::new(),
            history_delete_confirm: None,
            history_export_confirm: false,
            bookmark_delete_confirm: None,
            private_bookmark_pending: None,
            download_delete_confirm: None,
            download_cancel_confirm: None,
            download_clear_confirm: None,
            download_open_confirm: None,
            download_open_lock: None,
            bookmark_sort_open: false,
            favicon_cache: FaviconCache::default(),
            profile: profile_name(),
            restoring: true,
            proxy: proxy.clone(),
            shared_ctx: None,
            private_ctx: None,
            hwnd,
            scale,
        };

        let restored: Vec<SessionTab> = app.store.session.tabs.clone();
        // Semua tab sesi dipulihkan, tanpa batas 20:
        // tab latar tidak membuat WebView sampai
        // diaktifkan, jadi tidak ada alasan RAM buat
        // memotong dan menghilangkan tab permanen.
        let startup = startup_url(std::env::args());
        let active_want = if restored.is_empty() { 0 } else { app.store.session.active.min(restored.len() - 1) };
        let pinned: Vec<bool> = restored.iter().map(|t| t.pinned).collect();
        let order = pinned_partition_order(&pinned);
        let active_new = order.iter().position(|i| *i == active_want).unwrap_or(active_want);
        if restored.is_empty() && startup.is_none() {
            app.new_tab(&window, Kind::Normal, HOME_URL, win_w, win_h, true);
        }
        for orig in order.iter() {
            let t = &restored[*orig];
            app.new_tab(&window, Kind::Normal, &canonical_url(&t.url), win_w, win_h, false);
            let idx = app.tabs.len() - 1;
            app.tabs[idx].title = if t.title.is_empty() { app.tabs[idx].title.clone() } else { t.title.clone() };
            app.tabs[idx].pinned = t.pinned;
            app.tabs[idx].muted = t.muted && t.url != HOME_URL;
            let grup_pulih = sanitize_group_name(t.group.as_deref()).filter(|g| {
                let mut unik: Vec<&str> = Vec::new();
                for x in app.tabs.iter().filter_map(|x| x.group.as_deref()) {
                    if !unik.contains(&x) { unik.push(x); }
                }
                unik.contains(&g.as_str()) || unik.len() < MAX_TAB_GROUPS
            });
            if can_group_tab(Kind::Normal.as_str(), &app.tabs[idx].url.clone(), t.pinned) {
                app.tabs[idx].group = grup_pulih;
            }
        }
        let groups_pulih: Vec<Option<String>> = app.tabs.iter().map(|t| t.group.clone()).collect();
        app.collapsed_groups = sanitize_collapsed_groups(&app.store.session.collapsed_groups.clone(), &groups_pulih);
        if let Some(url) = startup {
            app.new_tab(&window, Kind::Normal, &url, win_w, win_h, true);
        } else if !restored.is_empty() {
            app.active = active_new;
            if let Some(g) = app.tabs.get(app.active).and_then(|t| t.group.clone()) {
                app.collapsed_groups.retain(|c| c != &g);
            }
        }
        app.restoring = false;
        app.save_session();
        // WebView situs pertama dibuat sesudah event loop jalan:
        // dibuat sebelum itu gagal state 0x8007139F di Windows asli
        // dan tab aktif tampil kosong. Tick pertama membangunkan
        // tab aktif; beranda native tidak butuh webview.
        let mut pending_wake = true;
        if let Some(ram) = ram_mb() { app.ram = ram; }
        app.sync();
        // Pemberitahuan crash/cadangan/rusak sekali per launch
        // profil ini, toast chrome native tanpa WebView2.
        // Tab tetap dipulihkan seperti biasa di atas: tab
        // latar tetap tidur, sesi kosong sesudah crash tetap
        // beranda native, tidak ada tab karangan.
        if let Some(msg) = startup_notice(
            app.store.startup,
            restored.len(),
            &app.store.settings.lang,
        ) {
            native::show_toast(hwnd, msg);
        }

        let mut last_tick = Instant::now();
        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(500));
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    app.flush_source_saves(true);
                    app.save_session_clean();
                    *control_flow = ControlFlow::Exit;
                }
                Event::WindowEvent {
                    event: WindowEvent::Resized(size),
                    ..
                } => {
                    let scale = window.scale_factor();
                    app.scale = scale;
                    win_w = size.width as f64 / scale;
                    win_h = size.height as f64 / scale;
                    app.layout(win_w, win_h);
                    app.sync();
                }
                Event::WindowEvent {
                    event: WindowEvent::ScaleFactorChanged { scale_factor, new_inner_size },
                    ..
                } => {
                    // DPI ganti saat jalan (pindah monitor /
                    // ubah scaling): scale native, layout
                    // webview, dan geometri logis mengikuti
                    // tanpa restart.
                    app.scale = scale_factor;
                    win_w = new_inner_size.width as f64 / scale_factor;
                    win_h = new_inner_size.height as f64 / scale_factor;
                    app.layout(win_w, win_h);
                    app.sync();
                }
                Event::UserEvent(ev) => {
                    handle_event(&mut app, &window, ev, win_w, win_h);
                    app.layout(win_w, win_h);
                    app.sync();
                }
                // Bangun WaitUntil datang sebagai ResumeTimeReached,
                // bukan MainEventsCleared: tanpa ini tick 1 detik
                // (meter RAM, tidur tab, kedaluwarsa sekali pakai)
                // berhenti saat idle dan angka RAM stuck.
                Event::MainEventsCleared
                | Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                    app.flush_source_saves(false);
                    if pending_wake {
                        pending_wake = false;
                        let i = app.active;
                        app.activate(&window, i, win_w, win_h);
                        app.layout(win_w, win_h);
                        app.sync();
                    }
                    if last_tick.elapsed() >= Duration::from_secs(1) {
                        last_tick = Instant::now();
                        if let Some(ram) = ram_mb() { app.ram = ram; }
                        let now = now_unix();
                        let expired: Vec<usize> = app
                            .tabs
                            .iter()
                            .enumerate()
                            .filter(|(_, t)| {
                                t.kind == Kind::SekaliPakai
                                    && sekali_pakai_expired(
                                        t.created,
                                        now,
                                        t.sekali_minutes,
                                    )
                            })
                            .map(|(i, _)| i)
                            .collect();
                        for i in expired.into_iter().rev() {
                            app.close_tab(&window, i, win_w, win_h);
                        }
                        let limit = app.store.settings.memory_limit_mb;
                        let idle_limit = app.store.settings.idle_sleep_minutes;
                        // Setting idle user dihormati: tab latar
                        // bersih tidur sesudah menit yang dipilih,
                        // atau lebih cepat kalau RAM melewati batas.
                        // Tab sibuk (form kotor/media main) hanya
                        // ditidurkan pada tekanan RAM keras
                        // (>1,5x batas); tab aktif/PiP/job tidak
                        // pernah (dijaga sleep_tab).
                        let hard = ram_pressure_hard(app.ram, limit);
                        for i in 0..app.tabs.len() {
                            let idle = app.tabs[i].last_active.elapsed().as_secs();
                            if app.tabs[i].view.is_some()
                                && (!app.tabs[i].busy || hard)
                                && should_sleep(i == app.active, idle, idle_limit, app.ram, limit)
                            {
                                app.sleep_tab(i);
                            }
                        }
                        // Maks 3 bangun, tapi hanya tab bersih yang
                        // sudah 25 detik di latar yang boleh
                        // ditidurkan: berganti-ganti 4 tab cepat
                        // tidak mematikan tab keempat seketika.
                        // Tab pemilik PiP tidak dihitung ke batas
                        // maks 3 bangun dan tidak pernah dipilih
                        // buat ditidurkan selama PiP aktif.
                        let awake: Vec<(usize, u64)> = app
                            .tabs
                            .iter()
                            .enumerate()
                            .filter(|(_, t)| {
                                t.view.is_some()
                                    && !t.busy
                                    && app.pip_tab != Some(t.id)
                            })
                            .map(|(i, t)| (i, t.last_active.elapsed().as_secs()))
                            .collect();
                        for i in tabs_to_sleep(&awake, app.active, 3) {
                            if app.tabs[i].last_active.elapsed() >= Duration::from_secs(25) {
                                app.sleep_tab(i);
                            }
                        }
                        app.layout(win_w, win_h);
                        app.sync();
                    }
                }
                _ => {}
            }
        });
    }

    fn handle_event(app: &mut App, window: &tao::window::Window, ev: UserEvent, w: f64, h: f64) {
        match ev {
            UserEvent::Wake => {
                for action in native::take_actions() {
                    handle_action(app, window, action, w, h);
                }
            }
            UserEvent::Nav(id, url, new_document) => {
                let mut save_lru = false;
                // Favicon: origin beda dibersihkan ke penanda
                // netral saat navigasi mulai (hasil terbang jadi
                // basi lewat watermark); tab normal boleh langsung
                // memakai cache memori profilnya, privat/sekali
                // pakai tidak pernah membaca cache.
                let favicon_origin = site_origin(&url);
                let mut favicon_key = None;
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) {
                    if favicon_nav_action(tab.favicon_origin.as_deref(), &url)
                        == FaviconNav::Clear
                    {
                        tab.favicon = None;
                        tab.favicon_origin = None;
                        tab.favicon_watermark = favicon_watermark_now();
                        if tab.kind == Kind::Normal {
                            if let Some(origin) = &favicon_origin {
                                favicon_key =
                                    Some(favicon_cache_key(&app.profile, origin));
                            }
                        }
                    }
                }
                if let Some(key) = favicon_key {
                    if let Some(pixels) = app.favicon_cache.get(&key) {
                        if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) {
                            tab.favicon = Some(pixels);
                            tab.favicon_origin = favicon_origin.clone();
                        }
                    }
                }
                // Alamat tab pemilik persetujuan klik pertama
                // bookmark privat/sekali pakai berubah karena
                // navigasi/redirect: persetujuan batal, klik
                // berikutnya peringatan ulang buat alamat
                // barunya (Hermod).
                if app
                    .private_bookmark_pending
                    .as_ref()
                    .map(|(armed, _)| armed.tab_id == id && armed.url != canonical_url(&url))
                    .unwrap_or(false)
                {
                    app.private_bookmark_pending = None;
                }
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) {
                    tab.url = canonical_url(&url);
                    // Dokumen baru: busy halaman lama
                    // (form kotor/media) tidak bocor ke
                    // halaman berikutnya. Rute SPA
                    // sedokumen tidak mereset: dokumennya
                    // sama, busy-nya masih sah.
                    if new_document {
                        tab.busy = false;
                        tab.loading = true;
                        tab.crashed = false;
                    }
                    // Zoom per situs diterapkan saat navigasi
                    // mulai (event ini), bukan sesudah tampil:
                    // tab normal ke origin lain memakai zoom
                    // tersimpan origin tujuan, tidak ada entri
                    // berarti 100%. Tab privat/sekali pakai tidak
                    // membaca entri profil. Navigasi yang diblokir
                    // adblock tidak mengubah zoom tab.
                    if tab.kind == Kind::Normal
                        && site_origin(&url).is_some()
                        && !(app.store.settings.adblock && is_blocked_url(&url))
                    {
                        let stored = app.store.settings.site_zoom_for(&url);
                        tab.zoom = stored.unwrap_or(1.0);
                        if let Some(view) = &tab.view {
                            let _ = view.zoom(tab.zoom);
                        }
                        save_lru = stored.is_some();
                    }
                }
                if save_lru {
                    app.store.save_settings();
                }
                // Tab mode baca navigasi ke URL lain (redirect
                // halaman sendiri termasuk): isi lama basi,
                // dibersihkan dan panel jujur tidak tersedia.
                // Navigasi yang sama persis tidak mengganggu.
                if app.panel == Panel::Reader && app.reader_tab == Some(id) {
                    let sekarang = app
                        .tabs
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| t.url.clone())
                        .unwrap_or_default();
                    if sekarang != app.reader_url {
                        app.reader_doc = None;
                        app.reader_pending = None;
                        app.reader_unavailable = true;
                        app.reader_url = sekarang;
                    }
                }
                // Error sertifikat host lain tidak lagi
                // berlaku sesudah tab navigasi; host yang
                // sama tetap dilabeli tidak valid.
                if let Some(host) = host_of(&url) {
                    app.cert_errors
                        .retain(|(tab_id, h, _)| *tab_id != id || *h == host);
                } else {
                    app.cert_errors.retain(|(tab_id, _, _)| *tab_id != id);
                }
                // Tab navigasi: pertanyaan izin halaman
                // lama ditolak sekali, halaman peminta
                // sudah pergi.
                app.deny_permission_asks_for_tab(id);
                // Tab pemilik panel QR navigasi ke alamat
                // bersih lain (redirect halaman sendiri
                // termasuk): QR lama basi, panel ditutup dan
                // matriksnya dibuang dari memori, tidak
                // pernah menampilkan alamat halaman lama.
                // Navigasi yang alamat bersihnya sama persis
                // tidak mengganggu.
                if app.panel == Panel::QrAddress && app.qr_tab == Some(id) {
                    let sekarang = app
                        .tabs
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| t.url.clone())
                        .unwrap_or_default();
                    if qr_address(&sekarang).as_deref() != Some(app.qr_address.as_str()) {
                        app.clear_qr();
                        app.panel = Panel::None;
                    }
                }
                // Tab panel info keamanan navigasi ke URL
                // lain: data cookie lama dibersihkan dan
                // panel jujur tidak tersedia sampai dibuka
                // ulang. URL sama persis tidak mengganggu.
                if app.panel == Panel::SiteInfo && app.site_info_tab == Some(id) {
                    let sekarang = app
                        .tabs
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| t.url.clone())
                        .unwrap_or_default();
                    if sekarang != app.site_info_url {
                        app.site_info_pending = None;
                        app.site_info_cookies.clear();
                        app.site_info_total = 0;
                        app.site_info_keys.clear();
                        app.site_info_confirm_delete = false;
                        app.site_info_state = SiteInfoState::Unavailable;
                        // Baris "Tanya dulu" milik halaman
                        // lama tidak dibawa ke halaman baru.
                        app.site_info_revoked.clear();
                        app.site_info_url = sekarang;
                    }
                }
                // Tab pemilik PiP navigasi ke URL lain: halaman
                // asal dan jendela PiP-nya hilang, status PiP
                // host dibersihkan biar tabnya kembali boleh
                // tidur. Navigasi sehalaman (URL sama persis)
                // tidak mengganggu PiP yang lagi jalan.
                if app.pip_tab == Some(id)
                    && app
                        .tabs
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| t.url.as_str())
                        != Some(app.pip_url.as_str())
                {
                    app.pip_tab = None;
                    app.pip_token = 0;
                    app.pip_url.clear();
                }
                if app.pip_pending.as_ref().map(|(_, tab_id, _)| *tab_id) == Some(id) {
                    // Hanya navigasi ke URL lain yang membatalkan
                    // permintaan; URL pending yang sama persis
                    // dibiarkan, hasil IPC tetap divalidasi.
                    let sama = app
                        .pip_pending
                        .as_ref()
                        .map(|(_, _, pending_url)| {
                            app.tabs
                                .iter()
                                .find(|t| t.id == id)
                                .map(|t| &t.url)
                                == Some(pending_url)
                        })
                        .unwrap_or(false);
                    if !sama {
                        app.pip_pending = None;
                    }
                }
            }
            UserEvent::SourceChanged(id, url, new_document) => {
                // Rute SPA / Source bergeser: alamat yang
                // tidak boleh tampil tidak pernah jadi
                // alamat tab.
                if !source_change_accepted(&url) {
                    return;
                }
                let sekarang = app
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| t.url.clone());
                let Some(sekarang) = sekarang else { return };
                if sekarang == canonical_url(&url) {
                    // HistoryChanged bisa mendahului
                    // SourceChanged dokumen baru: busy
                    // halaman lama tetap wajib direset.
                    if new_document {
                        if let Some(tab) =
                            app.tabs.iter_mut().find(|t| t.id == id)
                        {
                            tab.busy = false;
                        }
                    }
                    return;
                }
                // Satu jalur commit yang sama dengan
                // navigasi dokumen: alamat, favicon
                // origin, zoom, error sertifikat, dan
                // panel basi (reader/QR/info situs/PiP)
                // semuanya ikut bergeser.
                handle_event(
                    app,
                    window,
                    UserEvent::Nav(id, url.clone(), new_document),
                    w,
                    h,
                );
                if !new_document {
                    // Rute pushState/hash sedokumen tidak
                    // memicu Loaded: riwayat+sesi dicatat
                    // lewat debounce, rute terakhir saja.
                    app.schedule_source_save(id, &url);
                }
            }
            UserEvent::NavBlocked(_id, adblock) => {
                // Alamat tab tidak berubah (handler sudah
                // menolak sebelum commit); user tetap
                // dikabari, tanpa URL di toast.
                let en = app.store.settings.lang == "en";
                native::show_toast(app.hwnd, nav_blocked_label(en, adblock));
            }
            UserEvent::SiteCookies(token, id, _url, result) => {
                // Hasil cookie host divalidasi token + id
                // tab + URL tab aktif; basi dibuang.
                let pending = app
                    .site_info_pending
                    .as_ref()
                    .map(|(t, i, u)| (*t, *i, u.as_str()));
                let (active_id, active_url) = app
                    .tabs
                    .get(app.active)
                    .map(|t| (t.id, t.url.as_str()))
                    .unwrap_or((0, ""));
                if app.panel == Panel::SiteInfo
                    && site_cookies_current(pending, token, id, active_id, active_url)
                {
                    app.site_info_pending = None;
                    match result {
                        Some((total, shown, keys)) => {
                            app.site_info_total = total;
                            app.site_info_cookies = shown;
                            app.site_info_keys = keys;
                            app.site_info_state = SiteInfoState::Ready;
                        }
                        None => {
                            app.site_info_cookies.clear();
                            app.site_info_total = 0;
                            app.site_info_keys.clear();
                            app.site_info_state = SiteInfoState::Unavailable;
                        }
                    }
                }
            }
            UserEvent::PdfDone(token, ok, temp) => {
                app.finish_pdf(token, ok, &temp);
            }
            UserEvent::ScreenshotDone(token, ok, temp) => {
                app.finish_screenshot(token, ok, &temp);
            }
            UserEvent::PermissionAsk(_token) => {
                // Pertanyaan izin dari host: panel native
                // dibuka di atas halaman (webview yang
                // sama disembunyikan layout, nol renderer/
                // proses baru). Antrean kosong berarti
                // sudah dijawab/ditolak jalur lain.
                if !app.perm_shared.borrow().pending.is_empty() {
                    app.clear_suggestions();
                    app.clear_tab_search();
                    app.clear_bookmark_search();
                    app.clear_history_search();
                    app.clear_reading_search();
                    app.clear_reader();
                    app.clear_site_info();
                    app.clear_qr();
                    app.panel = Panel::PermissionAsk;
                    native::focus_main(app.hwnd);
                }
            }
            UserEvent::CertError(id, uri, code) => {
                // Kategori error sertifikat dari host per
                // tab+host, memori saja; tindakan bawaan
                // WebView2 tidak diubah, tidak ada bypass.
                if let Some(host) = host_of(&uri) {
                    app.cert_errors
                        .retain(|(tab_id, h, _)| !(*tab_id == id && *h == host));
                    app.cert_errors.push((id, host, code));
                }
            }
            UserEvent::Title(id, title) => {
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) {
                    if !title.trim().is_empty() {
                        tab.title = title;
                    }
                }
            }
            UserEvent::Loaded(id, url) => {
                // Tab yang bangun dari tidur kembali ke posisi
                // scroll terakhirnya.
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) {
                    tab.loading = false;
                    if tab.restore_scroll {
                        tab.restore_scroll = false;
                        if let Some(view) = &tab.view {
                            let _ = view.evaluate_script(&format!(
                                "window.scrollTo(0,{})",
                                tab.scroll_y as i64
                            ));
                        }
                    }
                }
                let found = app
                    .tabs
                    .iter_mut()
                    .find(|t| t.id == id)
                    .map(|t| {
                        let skip = t.skip_history_once;
                        t.skip_history_once = false;
                        (t.kind, t.title.clone(), skip)
                    });
                if let Some((kind, title, skip_history)) = found {
                    if kind == Kind::Normal
                        && !skip_history
                        && (url.starts_with("http://")
                            || url.starts_with("https://")
                            || url.starts_with("file:"))
                    {
                        app.store.add_history(&title, &url, now_unix());
                        let ok = app.store.save_history();
                        app.note_save(ok);
                    }
                }
                // Jaga-jaga halaman dari cache yang tidak
                // memicu FaviconChanged: minta sekali sesudah
                // muat selesai. Token+origin membuang yang basi.
                if let Some(origin) = site_origin(&url) {
                    if let Some(view) = app
                        .tabs
                        .iter()
                        .find(|t| t.id == id)
                        .and_then(|t| t.view.as_ref())
                    {
                        request_favicon(view, id, origin, app.proxy.clone());
                    }
                }
                app.save_session();
            }
            UserEvent::Favicon(id, token, origin, pixels) => {
                let mut cache_put = None;
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) {
                    if favicon_result_current(token, tab.favicon_watermark, &origin, &tab.url) {
                        tab.favicon_watermark = token;
                        tab.favicon_origin = Some(origin.clone());
                        tab.favicon = pixels.clone();
                        // Hanya tab normal yang masuk cache memori
                        // profil; privat/sekali pakai hidup di tab
                        // ini saja dan dibuang saat tab ditutup.
                        if tab.kind == Kind::Normal {
                            if let Some(pixels) = pixels {
                                cache_put = Some((
                                    favicon_cache_key(&app.profile, &origin),
                                    pixels,
                                ));
                            }
                        }
                    }
                }
                if let Some((key, pixels)) = cache_put {
                    app.favicon_cache.put(key, pixels);
                    // Saran yang lagi tampil ikut dapat ikon
                    // aslinya tanpa mengetik ulang; maksimal 8
                    // baris, peek cache profil aktif saja.
                    for suggestion in &mut app.suggestions {
                        if suggestion.favicon.is_none() {
                            suggestion.favicon = suggestion_favicon(
                                &app.favicon_cache,
                                &app.profile,
                                &suggestion.url,
                            );
                        }
                    }
                }
            }
            UserEvent::NewWindow(url, kind, source_id, user_initiated, opener_seq) => {
                // Daftar izin dulu sebelum tab dibuat:
                // skema berbahaya tidak membuka tab, tidak
                // jadi pencarian (query-nya bisa memuat
                // token tab privat), dan toast-nya tanpa
                // URL (Bragi). Jenis anak jenis tertangkap
                // tab sumbernya, bukan Normal (Freya).
                // Sesudah itu keputusan popunder: popup
                // otomatis dan jaringan iklan diblokir,
                // bukaan lintas situs bukan klik tautan
                // dibuka di latar tanpa mencuri fokus.
                match new_window_target(&url) {
                    NewWindowTarget::Open(url) => {
                        let en = app.store.settings.lang == "en";
                        let source_url = app
                            .tabs
                            .iter()
                            .find(|t| t.id == source_id)
                            .map(|t| t.url.clone())
                            .unwrap_or_default();
                        // Gestur dikonsumsi bukaan pertama
                        // dari tab sumbernya dan hanya sah
                        // dalam jendela pendek: satu klik
                        // tautan asli tidak melisensi
                        // popunder berikutnya.
                        let gesture_on_link = match app.last_gesture {
                            Some((tab, at, link)) if tab == source_id => {
                                app.last_gesture = None;
                                gesture_link_fresh(
                                    at.elapsed().as_millis() as u64,
                                    link,
                                )
                            }
                            _ => false,
                        };
                        let now = Instant::now();
                        app.background_opens.retain(|(_, at)| {
                            now.duration_since(*at) < Duration::from_secs(30)
                        });
                        let recent = app
                            .background_opens
                            .iter()
                            .filter(|(tab, _)| *tab == source_id)
                            .count();
                        // Pengecualian situs halaman sumber
                        // mematikan blokir tujuan iklan buat
                        // popup ini, sama dengan interceptor
                        // dan navigasi tab sumbernya. Tab
                        // sumber privat/Sekali Pakai atau
                        // yang sudah tertutup tidak pernah
                        // memakai pengecualian tersimpan.
                        let source_tab = app
                            .tabs
                            .iter()
                            .find(|t| t.id == source_id && t.kind == Kind::Normal);
                        let source_host = source_tab
                            .map(|t| t.adblock.host.borrow().clone())
                            .unwrap_or_default();
                        // Host tujuan yang sendiri
                        // dikecualikan juga lolos, sama
                        // dengan dibuka langsung; hanya
                        // dari tab sumber normal.
                        let target_excepted = source_tab.is_some()
                            && host_of(&url).is_some_and(|target_host| {
                                adblock_exception_entry_for_host(
                                    &app.adblock_exceptions.borrow(),
                                    &target_host,
                                )
                                .is_some()
                            });
                        let decision = new_window_decision(
                            &url,
                            &source_url,
                            user_initiated,
                            gesture_on_link,
                            adblock_active_for_host(
                                app.adblock_on.get(),
                                &app.adblock_exceptions.borrow(),
                                &source_host,
                            ) && !target_excepted,
                            recent,
                        );
                        // Tujuan terblokir yang lolos karena
                        // situs sumber atau host tujuannya
                        // dikecualikan membawa izin dokumen
                        // satu kali ke tab barunya, supaya
                        // handler navigasi/interceptor tab
                        // itu tidak memblokir ulang tujuan
                        // yang sudah diputuskan boleh di
                        // sini, termasuk sesudah navigasi
                        // about:blank awal tab opener.
                        let adblock_allow_host = if app.adblock_on.get()
                            && is_blocked_url(&url)
                            && (target_excepted
                                || adblock_exception_entry_for_host(
                                    &app.adblock_exceptions.borrow(),
                                    &source_host,
                                )
                                .is_some())
                        {
                            host_of(&url)
                        } else {
                            None
                        };
                        match decision {
                            NewWindowDecision::OpenActive => {
                                app.open_new_window_tab(
                                    window,
                                    kind,
                                    source_id,
                                    &url,
                                    w,
                                    h,
                                    true,
                                    opener_seq,
                                    adblock_allow_host,
                                );
                            }
                            NewWindowDecision::OpenBackground => {
                                app.background_opens
                                    .push((source_id, Instant::now()));
                                let host = host_of(&url);
                                app.open_new_window_tab(
                                    window,
                                    kind,
                                    source_id,
                                    &url,
                                    w,
                                    h,
                                    false,
                                    opener_seq,
                                    adblock_allow_host,
                                );
                                native::show_toast(
                                    app.hwnd,
                                    &new_window_decision_label(
                                        &decision,
                                        host.as_deref(),
                                        en,
                                    ),
                                );
                            }
                            blocked => {
                                complete_opener(opener_seq, None);
                                native::show_toast(
                                    app.hwnd,
                                    &new_window_decision_label(
                                        &blocked, None, en,
                                    ),
                                );
                            }
                        }
                    }
                    NewWindowTarget::Blocked => {
                        complete_opener(opener_seq, None);
                        let en = app.store.settings.lang == "en";
                        native::show_toast(app.hwnd, new_window_blocked_label(en));
                    }
                }
            }
            UserEvent::ZoomChanged(tab_id, zoom) => {
                let zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    if (tab.zoom - zoom).abs() > 0.001 {
                        tab.zoom = zoom;
                        if tab.kind == Kind::Normal
                            && app.store.settings.set_site_zoom(&tab.url.clone(), zoom)
                        {
                            app.store.save_settings();
                        }
                    }
                }
            }
            UserEvent::ProcessFailed(tab_id, kind_code, exit_code) => {
                app.handle_process_failed(
                    window, tab_id, kind_code, exit_code, w, h,
                );
            }
            UserEvent::DownloadStarted(name, path, url, kind, tab_id) => {
                // Unduhan hasil coba lagi mengganti entri
                // gagal/dibatalkan lamanya di tempat: posisi
                // baris sama, status/kecepatan/ETA direset,
                // jumlah percobaan naik. Yang tidak cocok
                // dengan entri menunggu mana pun entri baru
                // seperti biasa. Privat/Sekali Pakai tampil
                // selama jalan/jeda supaya bisa dijeda;
                // terminal tinggal selama sesinya hidup
                // buat dibuka/dicoba lagi
                // (refresh_downloads).
                let pending: Vec<(bool, &str, &str)> = app
                    .downloads
                    .iter()
                    .filter(|d| d.retry_pending.is_some())
                    .map(|d| (d.kind == kind, d.url.as_str(), d.name.as_str()))
                    .collect();
                let claim = download_retry_claim(&pending, &url, &name)
                    .and_then(|at| {
                        app.downloads
                            .iter()
                            .enumerate()
                            .filter(|(_, d)| d.retry_pending.is_some())
                            .nth(at)
                            .map(|(i, _)| i)
                    });
                match claim {
                    Some(at) => {
                        let en = app.store.settings.lang == "en";
                        let d = &mut app.downloads[at];
                        d.name = name;
                        d.path = path;
                        d.url = url;
                        d.tab_id = tab_id;
                        d.state = "jalan".into();
                        d.received = 0;
                        d.total = 0;
                        d.can_resume = false;
                        d.missing = false;
                        d.retries += 1;
                        d.retry_pending = None;
                        d.speed = DownloadSpeed::default();
                        native::show_toast(
                            app.hwnd,
                            if en {
                                "Retry started. The old partial file was not automatically deleted."
                            } else {
                                "Coba lagi dimulai. Berkas parsial lama tidak dihapus otomatis."
                            },
                        );
                    }
                    None => {
                        if kind != Kind::Normal {
                            let en = app.store.settings.lang == "en";
                            native::show_toast(
                                app.hwnd,
                                if en {
                                    "Private download: the file stays in your Downloads folder."
                                } else {
                                    "Unduhan privat: berkasnya tetap tinggal di folder Unduhan."
                                },
                            );
                        }
                        app.downloads.push(Download {
                        name,
                        path,
                        url,
                        kind,
                        tab_id,
                        state: "jalan".into(),
                        received: 0,
                        total: 0,
                        can_resume: false,
                        missing: false,
                        retries: 0,
                        retry_pending: None,
                            speed: DownloadSpeed::default(),
                        })
                    }
                }
            }
            UserEvent::DownloadDone(url, path, ok, kind) => {
                // Operation menentukan: event selesai wry ikut
                // terpanggil saat jeda (interrupted), jadi
                // refresh dulu. Fallback di bawah hanya buat
                // entri yang operation-nya sudah tidak ada
                // (terlepas lewat batas 32/gagal ditangkap).
                app.refresh_downloads();
                let ops: Vec<_> = app.download_ops.borrow().clone();
                let idx = app.downloads.iter().rposition(|d| {
                    d.kind == kind
                        && (d.state == "jalan" || d.state == "jeda")
                        && download_op_lookup(&ops, &d.path, &d.name).is_none()
                        && match &path {
                            Some(p) => &d.path == p || d.url == url,
                            None => d.url == url,
                        }
                });
                if let Some(p) = &path {
                    app.download_reserved
                        .borrow_mut()
                        .retain(|r| !r.eq_ignore_ascii_case(p));
                }
                if let Some(idx) = idx {
                    // Terminal privat/Sekali Pakai tinggal
                    // selama sesinya hidup (selesai buat
                    // dibuka, gagal buat coba lagi);
                    // refresh_downloads yang menghapusnya
                    // saat sesi ditutup.
                    app.downloads[idx].state =
                        if ok { "selesai".into() } else { "gagal".into() };
                    app.downloads[idx].can_resume = false;
                    if let Some(p) = path {
                        app.downloads[idx].path = p;
                    }
                }
            }
            UserEvent::Ipc(sender, body) => {
                // Payload IPC sah (shortcut/state/mode baca/PiP)
                // semuanya di bawah batas mode baca; yang
                // lebih besar ditolak sebelum parse apa pun.
                if body.len() > READER_MAX_PAYLOAD_BYTES {
                    return;
                }
                if let Ok(v) = serde_json::from_str::<Value>(&body) {
                    if v.get("cmd").and_then(|c| c.as_str()) == Some("reader") {
                        // Hasil ekstraksi mode baca: parse +
                        // sanitasi + batas di logic.rs, lalu
                        // token/id tab/URL harus masih sama
                        // persis dengan permintaan pending dan
                        // tab aktif. Basi dibuang; token cocok
                        // tapi URL sudah berubah jadi label
                        // tidak tersedia, bukan panel menggantung.
                        if let Some((id, token, doc)) = parse_reader_payload(&body)
                            .filter(|(id, _, _)| *id == sender)
                        {
                            let pending = app
                                .reader_pending
                                .as_ref()
                                .map(|(t, i, u)| (*t, *i, u.as_str()));
                            let (active_id, active_url) = app
                                .tabs
                                .get(app.active)
                                .map(|t| (t.id, t.url.as_str()))
                                .unwrap_or((0, ""));
                            if app.panel == Panel::Reader
                                && reader_result_current(
                                    pending, id, token, active_id, active_url,
                                )
                            {
                                app.reader_pending = None;
                                if reader_available(&doc) {
                                    app.reader_doc = Some(doc);
                                    app.reader_unavailable = false;
                                } else {
                                    app.reader_reason = doc.unavailable;
                                    app.reader_doc = None;
                                    app.reader_unavailable = true;
                                }
                            } else if app.panel == Panel::Reader
                                && pending.map(|(t, i, _)| (t, i)) == Some((token, id))
                            {
                                app.reader_pending = None;
                                app.reader_doc = None;
                                app.reader_unavailable = true;
                            }
                        }
                    } else if v.get("cmd").and_then(|c| c.as_str()) == Some("pip") {
                        // Hasil picture-in-picture: host hanya
                        // menerima enum status pendek (parse +
                        // allowlist + batas payload di logic.rs,
                        // tanpa URL/judul). Hasil permintaan menu
                        // divalidasi token + id tab + URL saat
                        // meminta, basi dibuang; tab tidak harus
                        // aktif. Laporan pip_keluar dari listener
                        // leavepictureinpicture (jendela PiP
                        // ditutup user) dicocokkan ke tab pemilik
                        // dan token masuknya. Hasil halaman tidak
                        // dipakai buat keputusan keamanan apa pun.
                        if let Some((id, token, status)) = parse_pip_payload(&body)
                            .filter(|(id, _, _)| *id == sender)
                        {
                            let pending = app
                                .pip_pending
                                .as_ref()
                                .map(|(t, i, u)| (*t, *i, u.as_str()));
                            let tab_url = app
                                .tabs
                                .iter()
                                .find(|t| t.id == id)
                                .map(|t| t.url.as_str());
                            if pip_result_current(pending, id, token, tab_url) {
                                let url = app
                                    .pip_pending
                                    .as_ref()
                                    .map(|(_, _, u)| u.clone())
                                    .unwrap_or_default();
                                app.pip_pending = None;
                                match status {
                                    PipStatus::Masuk => {
                                        let diganti = matches!(
                                            app.pip_tab,
                                            Some(old) if old != id
                                        );
                                        app.pip_tab = Some(id);
                                        app.pip_token = token;
                                        app.pip_url = url;
                                        if diganti {
                                            native::show_toast(
                                                app.hwnd,
                                                pip_replaced_label(
                                                    app.store.settings.lang
                                                        == "en",
                                                ),
                                            );
                                        }
                                    }
                                    PipStatus::Keluar => {
                                        if app.pip_tab == Some(id) {
                                            app.pip_tab = None;
                                            app.pip_token = 0;
                                            app.pip_url.clear();
                                        }
                                    }
                                    gagal => {
                                        if let Some(label) = pip_label(
                                            gagal,
                                            app.store.settings.lang == "en",
                                        ) {
                                            native::show_toast(app.hwnd, label);
                                        }
                                    }
                                }
                            } else if status == PipStatus::Keluar
                                && app.pip_tab == Some(id)
                                && app.pip_token == token
                            {
                                app.pip_tab = None;
                                app.pip_token = 0;
                                app.pip_url.clear();
                            }
                        }
                    } else if v.get("cmd").and_then(|c| c.as_str()) == Some("gesture") {
                        // Gestur terakhir tab pengirim:
                        // token wajib cocok, payload hanya
                        // boolean klik-di-tautan.
                        let expected = app
                            .ipc_tokens
                            .iter()
                            .find(|(tid, _)| *tid == sender)
                            .map(|(_, tok)| *tok)
                            .unwrap_or(0);
                        if ipc_token_ok(
                            expected,
                            v.get("tok").and_then(|x| x.as_str()),
                        ) {
                            let link = v
                                .get("link")
                                .and_then(|x| x.as_bool())
                                .unwrap_or(false);
                            app.last_gesture =
                                Some((sender, Instant::now(), link));
                        }
                    } else if v.get("cmd").and_then(|c| c.as_str()) == Some("state") {
                        // Hanya tab pengirim sendiri, token
                        // webview-nya wajib cocok; id payload
                        // diabaikan sepenuhnya.
                        let expected = app
                            .ipc_tokens
                            .iter()
                            .find(|(tid, _)| *tid == sender)
                            .map(|(_, tok)| *tok)
                            .unwrap_or(0);
                        if ipc_token_ok(
                            expected,
                            v.get("tok").and_then(|x| x.as_str()),
                        ) {
                            if let Some(tab) =
                                app.tabs.iter_mut().find(|t| t.id == sender)
                            {
                                tab.busy = v.get("busy").and_then(|x| x.as_bool()).unwrap_or(false);
                                if let Some(y) =
                                    v.get("scroll").and_then(|x| x.as_f64())
                                {
                                    if y.is_finite() && y >= 0.0 {
                                        tab.scroll_y = y;
                                    }
                                }
                            }
                        }
                    } else if v.get("cmd").and_then(|c| c.as_str()) == Some("shortcut") {
                        // Shortcut hanya dari tab aktif, token
                        // cocok, dan aksi di allowlist keyboard
                        // host. Aksi menu saja tidak sah lewat
                        // IPC walau tokennya benar.
                        let expected = app
                            .ipc_tokens
                            .iter()
                            .find(|(tid, _)| *tid == sender)
                            .map(|(_, tok)| *tok)
                            .unwrap_or(0);
                        let action =
                            v.get("action").and_then(|x| x.as_str()).unwrap_or("");
                        let sender_active = app
                            .tabs
                            .get(app.active)
                            .map(|t| t.id == sender)
                            .unwrap_or(false);
                        if sender_active
                            && ipc_token_ok(
                                expected,
                                v.get("tok").and_then(|x| x.as_str()),
                            )
                            && ipc_shortcut_allowed(action)
                        {
                            shortcut_action(app, window, action, w, h);
                        }
                    }
                }
            }
        }
    }

    fn handle_action(app: &mut App, window: &tao::window::Window, action: Action, w: f64, h: f64) {
        // Konfirmasi hapus satu bookmark yang
        // dipersenjatai: Esc hanya membatalkannya (panel
        // dan saringan tetap), klik baris panel dinilai
        // click_bookmark_row, aksi lain apa pun
        // membatalkannya dulu baru jalan.
        app.expire_bookmark_delete_confirm();
        if app.bookmark_delete_confirm.is_some() {
            match &action {
                Action::Shortcut(a) if a == "stop" => {
                    app.bookmark_delete_confirm = None;
                    return;
                }
                Action::PanelRow(_) => {}
                _ => app.bookmark_delete_confirm = None,
            }
        }
        // Selama editor bookmark jalan: Enter/Esc editor
        // diteruskan, klik baris panel Bookmark diabaikan,
        // Esc dari jendela utama hanya membatalkan edit
        // (bukan stop muatan), dan aksi lain apa pun
        // membatalkan edit dulu baru jalan, jadi indeks
        // editor tidak pernah menunjuk bookmark yang salah.
        if app.bookmark_edit.is_some() {
            match &action {
                Action::BookmarkEditStep(_) | Action::BookmarkEditCancel => {}
                Action::PanelRow(_) if app.panel == Panel::Bookmarks => return,
                Action::Shortcut(a) if a == "stop" => {
                    app.cancel_bookmark_edit(true);
                    return;
                }
                _ => app.cancel_bookmark_edit(true),
            }
        }
        // Selama kolom cari bookmark memegang kolom
        // alamat: ketikan, klik baris panel (cari/hapus
        // saringan/buka/Edit/hapus bookmark hasil), Enter selesai, dan Esc keluar
        // saringan diteruskan; Esc jendela utama juga
        // hanya keluar saringan; aksi lain apa pun
        // membersihkan saringan dulu baru jalan, jadi
        // kueri tidak pernah tertinggal jadi alamat.
        if app.bookmark_search_active {
            match &action {
                Action::AddressEdited(_)
                | Action::PanelRow(_)
                | Action::BookmarkSearchApply
                | Action::BookmarkSearchCancel => {}
                Action::Shortcut(a) if a == "stop" => {
                    app.clear_bookmark_search();
                    return;
                }
                // Kueri tidak pernah jadi navigasi, walau
                // aksi Navigate sampai ke sini: anggap
                // Enter selesai seperti BookmarkSearchApply.
                Action::Navigate(_) => {
                    app.bookmark_search_active = false;
                    native::end_bookmark_search();
                    return;
                }
                _ => app.clear_bookmark_search(),
            }
        }
        // Sama buat kolom cari riwayat: ketikan, klik
        // baris panel (cari/hapus/buka hasil), Enter
        // selesai, dan Esc keluar saringan diteruskan;
        // Esc jendela utama juga hanya keluar saringan;
        // aksi lain apa pun membersihkan saringan dulu
        // baru jalan, jadi kueri tidak pernah tertinggal
        // jadi alamat.
        if app.history_search_active {
            match &action {
                Action::AddressEdited(_)
                | Action::PanelRow(_)
                | Action::ExportHistory
                | Action::HistorySearchApply
                | Action::HistorySearchCancel => {}
                Action::Shortcut(a) if a == "stop" => {
                    app.clear_history_search();
                    return;
                }
                Action::Navigate(_) => {
                    app.history_search_active = false;
                    native::end_history_search();
                    return;
                }
                _ => app.clear_history_search(),
            }
        }
        // Sama buat kolom cari daftar bacaan: ketikan,
        // klik baris panel (cari/pilihan status/hapus
        // saringan/buka/tandai/hapus hasil), Enter
        // selesai, dan Esc keluar saringan diteruskan;
        // Esc jendela utama juga hanya keluar saringan;
        // aksi lain apa pun membersihkan saringan dulu
        // baru jalan, jadi kueri tidak pernah tertinggal
        // jadi alamat.
        if app.reading_search_active {
            match &action {
                Action::AddressEdited(_)
                | Action::PanelRow(_)
                | Action::ReadingSearchApply
                | Action::ReadingSearchCancel => {}
                Action::Shortcut(a) if a == "stop" => {
                    app.clear_reading_search();
                    return;
                }
                Action::Navigate(_) => {
                    app.reading_search_active = false;
                    native::end_reading_search();
                    return;
                }
                _ => app.clear_reading_search(),
            }
        }
        // Konfirmasi ekspor riwayat yang dipersenjatai:
        // Esc hanya membatalkannya (panel dan saringan
        // tetap), klik kedua tombol ekspor meneruskannya
        // ke dialog, klik baris panel dinilai
        // click_history_row (yang membatalkannya), aksi
        // lain apa pun membatalkannya dulu baru jalan.
        if app.history_export_confirm {
            match &action {
                Action::Shortcut(a) if a == "stop" => {
                    app.history_export_confirm = false;
                    return;
                }
                Action::ExportHistory | Action::PanelRow(_) => {}
                _ => app.history_export_confirm = false,
            }
        }
        match action {
            Action::OpenExternal(url) => {
                native::bring_to_front(app.hwnd);
                if !url.is_empty() && url.len() <= 8192 {
                    if (url.starts_with("http://") || url.starts_with("https://")) && nav_allowed(&url) {
                        app.new_tab(window, Kind::Normal, &url, w, h, true);
                    }
                }
            }
            Action::Activate(i) => app.activate(window, i, w, h),
            Action::Close(i) => app.close_tab(window, i, w, h),
            Action::NewTab => app.new_tab_inherited(window, w, h),
            Action::Back => app.history_nav_active(true),
            Action::Forward => app.history_nav_active(false),
            Action::Reload => if app.tabs.get(app.active).is_some_and(|t| t.loading) { app.stop_active(); if let Some(t)=app.tabs.get_mut(app.active){t.loading=false;} } else { app.reload_active(window, false, w, h) },
            Action::Home => app.navigate_active(window, HOME_URL, w, h),
            Action::Star => app.toggle_bookmark_active(),
            Action::SleepOthers => app.sleep_others(),
            Action::Downloads => {
                app.set_panel(if app.panel == Panel::Downloads {
                    Panel::None
                } else {
                    Panel::Downloads
                });
            }
            Action::Navigate(url) => {
                // Jaga-jaga jalur Enter bilah alamat: selama
                // panel cari tab terbuka, teks kueri tidak
                // pernah jadi navigasi; Enter memilih hasil
                // pertama (native juga sudah memetakannya
                // ke PanelRow(0)).
                if app.panel == Panel::Tabs {
                    app.enter_tab_search(window, w, h);
                } else {
                    app.navigate_active(window, &url, w, h);
                }
            }
            Action::PanelRow(i) => match app.panel {
                Panel::Bookmarks => app.click_bookmark_row(window, i, w, h),
                Panel::History => app.click_history_row(window, i, w, h),
                Panel::Downloads => app.click_download(i),
                Panel::Settings => app.cycle_setting(i),
                Panel::Extensions => app.toggle_extension_row(i),
                Panel::Tabs => app.click_tab_search_row(window, i, w, h),
                // Klik baris tautan mode baca keluar mode
                // baca dan navigasi di tab yang sama; baris
                // teks biasa tidak melakukan apa-apa.
                Panel::Reader => app.click_reader_row(window, i, w, h),
                // Klik isi panel QR tidak navigasi.
                Panel::QrAddress => {}
                Panel::SiteInfo => app.click_site_info_row(i),
                Panel::Permissions => app.click_permission_row(i),
                Panel::PermissionAsk => app.click_permission_ask_row(i),
                Panel::ReadingList => app.click_reading_row(window, i, w, h),
                _ => {}
            },
            Action::PanelClose => {
                if app.panel == Panel::Reader {
                    app.close_reader();
                } else {
                    app.close_panel();
                    if app.tabs.get(app.active).map(|t| t.url == HOME_URL).unwrap_or(false) {
                        native::focus_addr(false);
                    }
                }
            }
            Action::ReaderScrollTop => {
                // Balik ke atas panel mode baca (daftar isi
                // di awal panel); hanya gulir panel yang
                // sama, dokumen tidak disentuh.
                if app.panel == Panel::Reader {
                    native::scroll_reader_to_row(app.hwnd, 0);
                }
            }
            Action::ReaderCopyText => app.copy_reader_text(),
            Action::ReaderSaveText => app.save_reader_text_dialog(),
            Action::ImportBookmarks => app.import_bookmarks_dialog(),
            Action::InstallExtension => app.install_extension_dialog(),
            Action::OpenExtensionsFolder => {
                let dir = app_dir().join("extensions");
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
            }
            Action::ExportBookmarks => app.export_bookmarks_dialog(),
            Action::ExportHistory => app.export_history_click(),
            Action::Shortcut(action) => shortcut_action(app, window, &action, w, h),
            Action::RenameGroup(old, new_raw) => {
                app.rename_group_active(&old, &new_raw, w, h)
            }
            Action::BookmarkEditStep(text) => app.bookmark_edit_step(&text),
            Action::BookmarkEditCancel => app.cancel_bookmark_edit(true),
            Action::BookmarkSearchApply => {
                // Selesai mengetik: saringan tetap berlaku,
                // panel tetap terbuka, kolom alamat kembali
                // ke URL tab aktif.
                app.bookmark_search_active = false;
                native::end_bookmark_search();
            }
            Action::BookmarkSearchCancel => app.clear_bookmark_search(),
            Action::HistorySearchApply => {
                // Selesai mengetik: saringan tetap
                // berlaku, panel tetap terbuka, kolom
                // alamat kembali ke URL tab aktif.
                app.history_search_active = false;
                native::end_history_search();
            }
            Action::HistorySearchCancel => app.clear_history_search(),
            Action::ReadingSearchApply => {
                // Selesai mengetik: saringan kata kunci +
                // status tetap berlaku, panel tetap
                // terbuka, kolom alamat kembali ke URL
                // tab aktif.
                app.reading_search_active = false;
                native::end_reading_search();
            }
            Action::ReadingSearchCancel => app.clear_reading_search(),
            Action::TabSearchMove(down) => {
                if app.panel == Panel::Tabs {
                    app.move_tab_search_highlight(down);
                }
            }
            Action::TabSearchEnter => {
                if app.panel == Panel::Tabs {
                    app.enter_tab_search(window, w, h);
                }
            }
            Action::AddressEdited(text) => app.address_edited(&text),
        }
    }

    fn shortcut_action(app: &mut App, window: &tao::window::Window, action: &str, w: f64, h: f64) {
        // Esc saat konfirmasi hapus bookmark
        // dipersenjatai hanya membatalkannya; panel dan
        // saringan tetap, muatan tidak dihentikan.
        app.expire_bookmark_delete_confirm();
        if action == "stop"
            && app.panel == Panel::Bookmarks
            && app.bookmark_delete_confirm.is_some()
        {
            app.bookmark_delete_confirm = None;
            return;
        }
        // Esc saat konfirmasi hapus/batalkan/bersihkan
        // entri unduhan dipersenjatai hanya
        // membatalkannya; panel Unduhan tetap terbuka.
        app.expire_download_confirms();
        if action == "stop"
            && app.panel == Panel::Downloads
            && (app.download_delete_confirm.is_some()
                || app.download_cancel_confirm.is_some()
                || app.download_clear_confirm.is_some()
                || app.download_open_confirm.is_some())
        {
            app.download_delete_confirm = None;
            app.download_cancel_confirm = None;
            app.download_clear_confirm = None;
            app.download_open_confirm = None;
            return;
        }
        // Editor bookmark memegang kolom alamat: shortcut
        // dari halaman/menu tidak merebutnya. Esc hanya
        // membatalkan edit.
        if app.bookmark_edit.is_some() {
            if action == "stop" {
                app.cancel_bookmark_edit(true);
            }
            return;
        }
        // Kolom cari bookmark memegang kolom alamat:
        // shortcut halaman/menu tidak merebutnya. Esc
        // hanya keluar saringan, panel kembali penuh.
        if app.bookmark_search_active {
            if action == "stop" {
                app.clear_bookmark_search();
            }
            return;
        }
        // Kolom cari riwayat memegang kolom alamat:
        // shortcut halaman/menu tidak merebutnya. Esc
        // hanya keluar saringan, panel kembali penuh.
        if app.history_search_active {
            if action == "stop" {
                app.clear_history_search();
            }
            return;
        }
        // Kolom cari daftar bacaan memegang kolom
        // alamat: shortcut halaman/menu tidak
        // merebutnya. Esc hanya keluar saringan, panel
        // kembali penuh.
        if app.reading_search_active {
            if action == "stop" {
                app.clear_reading_search();
            }
            return;
        }
        // Esc saat konfirmasi ekspor riwayat
        // dipersenjatai hanya membatalkannya; panel dan
        // saringan tetap, tidak ada yang diekspor.
        if action == "stop"
            && app.panel == Panel::History
            && app.history_export_confirm
        {
            app.history_export_confirm = false;
            return;
        }
        // Saringan riwayat masih berlaku sesudah Enter:
        // satu Esc keluar saringan dulu (panel tetap
        // terbuka), Esc berikutnya menutup panel.
        if action == "stop"
            && app.panel == Panel::History
            && !app.history_search_query.trim().is_empty()
        {
            app.clear_history_search();
            return;
        }
        // Saringan bookmark masih berlaku sesudah Enter:
        // satu Esc keluar saringan dulu (panel tetap
        // terbuka), Esc berikutnya menutup panel.
        if action == "stop"
            && app.panel == Panel::Bookmarks
            && !app.bookmark_search_query.trim().is_empty()
        {
            app.clear_bookmark_search();
            return;
        }
        // Saringan daftar bacaan masih berlaku sesudah
        // Enter (kata kunci atau status bukan Semua):
        // satu Esc keluar saringan dulu (panel tetap
        // terbuka), Esc berikutnya menutup panel.
        if action == "stop"
            && app.panel == Panel::ReadingList
            && app.reading_filter_active()
        {
            app.clear_reading_search();
            return;
        }
        if let Some(q) = action.strip_prefix("findq:") {
            if let Some(view) = app.tabs.get(app.active).and_then(|t| t.view.as_ref()) {
                let js = format!(
                    "window.find({})",
                    serde_json::to_string(q).unwrap_or_else(|_| "\"\"".into())
                );
                // Fokus tetap di kolom cari: Enter lagi
                // hasil berikut, Esc keluar.
                let _ = view.evaluate_script(&js);
            }
            return;
        }
        if let Some(q) = action.strip_prefix("findprev:") {
            if let Some(view) = app.tabs.get(app.active).and_then(|t| t.view.as_ref()) {
                let js = format!(
                    "window.find({}, false, true)",
                    serde_json::to_string(q).unwrap_or_else(|_| "\"\"".into())
                );
                let _ = view.evaluate_script(&js);
            }
            return;
        }
        if let Some(nama) = action.strip_prefix("renameGroup:") {
            // Editor nama grup memakai bilah alamat yang
            // sama: panel cari tab ditutup dulu (kueri
            // dibersihkan), jangan berebut kolom itu.
            if app.panel == Panel::Tabs {
                app.close_panel();
            }
            app.clear_suggestions();
            native::set_rename_mode(nama);
            return;
        }
        if let Some(nama) = action.strip_prefix("joinGroup:") {
            app.join_group_active(nama, w, h);
            return;
        }
        match action {
            "new" => app.new_tab_inherited(window, w, h),
            "newSekaliPakai" => app.new_tab(window, Kind::SekaliPakai, HOME_URL, w, h, true),
            "newPriv" => app.new_tab(window, Kind::Private, HOME_URL, w, h, true),
            // Menu saja, sengaja tanpa shortcut keyboard.
            "openPrivate" => app.open_private_active(window, w, h),
            // Menu saja, sengaja tanpa shortcut keyboard.
            "openDisposable" => app.open_disposable_active(window, w, h),
            "duplicate" => app.duplicate_tab(window, w, h),
            "pin" => app.toggle_pin_active(w, h),
            "newGroup" => app.new_group_active(w, h),
            "leaveGroup" => app.leave_group_active(w, h),
            "dissolveGroup" => app.dissolve_group_active(w, h),
            "closeGroup" => app.close_group_active(window, w, h),
            "toggleCollapse" => app.toggle_collapse_active(window, w, h),
            "moveLeft" => app.move_active_tab(-1, w, h),
            "moveRight" => app.move_active_tab(1, w, h),
            "mute" => app.toggle_mute_active(),
            "stop" => {
                // Satu Esc satu tingkat teratas (Athena/Hoenir):
                // panel terbuka ditutup dulu, baru stop muatan.
                // Mode baca kembali fokus ke halaman asal.
                if app.panel == Panel::Reader {
                    app.close_reader();
                } else if app.panel != Panel::None {
                    app.close_panel();
                } else {
                    app.stop_active();
                }
            }
            "back" => app.history_nav_active(true),
            "forward" => app.history_nav_active(false),
            "copyAddress" => app.copy_address_active(),
            "copyTitleAddress" => app.copy_title_address_active(),
            "copyCleanAddress" => app.copy_clean_address_active(),
            // Menu saja, sengaja tanpa shortcut keyboard.
            "showQrAddress" => app.open_qr_address(),
            // Menu saja, sengaja tanpa shortcut keyboard.
            "copyMarkdownLink" => app.copy_markdown_link_active(),
            // Menu saja, sengaja tanpa shortcut keyboard.
            "copyAllMarkdownLinks" => app.copy_all_markdown_links(),
            "pasteGo" => app.paste_go_active(window, w, h),
            "viewSource" => app.view_source_active(window, w, h),
            "reload" => app.reload_active(window, false, w, h),
            "hardReload" => app.reload_active(window, true, w, h),
            // Menu saja saat tombol beranda terlipat di
            // jendela sempit, tanpa shortcut keyboard baru:
            // jalur yang sama persis dengan klik tombolnya.
            // Maju terlipat memakai arm "forward" di atas.
            "home" => app.navigate_active(window, HOME_URL, w, h),
            "close" => {
                let i = app.active;
                app.close_tab(window, i, w, h);
            }
            "cycle" | "cyclePrev" => {
                // Ctrl+Tab melewati anggota tersembunyi grup
                // terlipat (Athena).
                let dir: i64 = if action == "cycle" { 1 } else { -1 };
                let groups: Vec<Option<String>> =
                    app.tabs.iter().map(|t| t.group.clone()).collect();
                if let Some(next) =
                    next_visible_index(&groups, &app.collapsed_groups, app.active, dir)
                {
                    app.activate(window, next, w, h);
                }
            }
            "jump1" | "jump2" | "jump3" | "jump4" | "jump5" | "jump6" | "jump7" | "jump8"
            | "jump9" => {
                // Lompat ke tab yang sudah ada saja: nol proses
                // baru, tab tidur tujuan bangun seperti diklik,
                // beranda tidak membuat WebView2 (Athena/Fenrir).
                let digit = action.as_bytes()[4] - b'0';
                // Ctrl+1..9 menghitung tab terlihat saja, label
                // grup terlipat dihitung satu (Athena).
                let groups: Vec<Option<String>> =
                    app.tabs.iter().map(|t| t.group.clone()).collect();
                let tampil = visible_tab_indices(&groups, &app.collapsed_groups);
                if let Some(pos) = tab_index_for_digit(digit as u32, tampil.len()) {
                    let index = tampil[pos];
                    if index != app.active {
                        app.activate(window, index, w, h);
                    }
                }
            }
            "reopen" => app.reopen_closed_tab(window, w, h),
            "restoreGroup" => app.restore_closed_group(window, w, h),
            "closeOthers" => app.close_other_tabs(window, false, w, h),
            "closeRight" => app.close_other_tabs(window, true, w, h),
            "addr" => native::focus_addr(true),
            "bookmark" => app.toggle_bookmark_active(),
            "bookmarkAll" => app.bookmark_all_tabs(),
            "bookmarks" => app.set_panel(Panel::Bookmarks),
            "history" => app.set_panel(Panel::History),
            "downloads" => app.set_panel(Panel::Downloads),
            "settings" => app.set_panel(Panel::Settings),
            "extensions" => app.set_panel(Panel::Extensions),
            // Menu + Ctrl+Shift+A.
            "tabSearch" => app.open_tab_search(),
            // Menu saja, tanpa shortcut tab baru.
            "reader" => app.open_reader(),
            // Menu saja, tanpa shortcut tab baru.
            "pip" => app.toggle_pip(w, h),
            // Menu saja, tanpa shortcut tab baru.
            "siteInfo" => app.open_site_info(),
            // Menu saja, tanpa shortcut tab baru.
            "sitePermissions" => app.open_site_permissions(),
            // Menu saja, tanpa shortcut tab baru.
            "addReadingList" => app.add_reading_active(),
            // Menu saja, tanpa shortcut tab baru.
            "readingList" => app.open_reading_list(),
            // Menu saja, sengaja tanpa shortcut keyboard.
            "savePdf" => app.save_pdf_active(),
            // Menu saja, sengaja tanpa shortcut keyboard.
            "saveScreenshot" => app.save_screenshot_active(),
            "translate" => {
                // Tab privat/sekali pakai tidak pernah
                // mengirim alamatnya ke Google Translate.
                let tab = app.tabs.get(app.active);
                if tab.is_some_and(|t| t.kind != Kind::Normal) {
                    native::show_toast(app.hwnd, if app.store.settings.lang == "en" { "Translate is off in private tabs" } else { "Terjemahan mati di tab privat" });
                } else {
                    let url = tab.map(|t| t.url.clone()).unwrap_or_default();
                    if let Some(t) = translate_url(&url, &app.store.settings.lang) {
                        app.navigate_active(window, &t, w, h);
                    }
                }
            }
            "find" => {
                // Kolom cari halaman memakai bilah alamat
                // yang sama: panel cari tab ditutup dulu
                // (kueri dibersihkan), jangan berebut kolom.
                if app.panel == Panel::Tabs {
                    app.close_panel();
                }
                app.clear_suggestions();
                native::set_find_mode();
            }
            "sleepOthers" => app.sleep_others(),
            "print" => {
                if let Some(view) = app.tabs.get(app.active).and_then(|t| t.view.as_ref()) {
                    let _ = view.print();
                }
            }
            "zoomIn" | "zoomOut" | "zoomReset" => {
                if let Some(tab) = app.tabs.get_mut(app.active) {
                    // Dibulatkan ke persepuluh biar kembali ke
                    // 100% persis (reset menghapus entri), tidak
                    // menyisakan 1.0000000000000002.
                    tab.zoom = match action {
                        "zoomIn" => ((tab.zoom + 0.1) * 10.0).round() / 10.0,
                        "zoomOut" => ((tab.zoom - 0.1) * 10.0).round() / 10.0,
                        _ => 1.0,
                    }
                    .clamp(ZOOM_MIN, ZOOM_MAX);
                    let zoom = tab.zoom;
                    if let Some(view) = &tab.view {
                        let _ = view.zoom(zoom);
                    }
                    // Hanya tab normal http/https yang disimpan ke
                    // profil (100% menghapus entri); privat/sekali
                    // pakai dan beranda/internal zoom tab saja.
                    if tab.kind == Kind::Normal
                        && app.store.settings.set_site_zoom(&tab.url.clone(), zoom)
                    {
                        app.store.save_settings();
                    }
                }
            }
            "fullscreen" => {
                let fs = window.fullscreen().is_some();
                window.set_fullscreen(if fs {
                    None
                } else {
                    Some(tao::window::Fullscreen::Borderless(None))
                });
            }
            _ => {}
        }
    }
}
