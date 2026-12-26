//! Hampa: browser Windows ringan, shell Rust + WebView2 (tao + wry).
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    println!("Hampa adalah aplikasi Windows (WebView2). Build: cargo xwin build --release --target x86_64-pc-windows-msvc");
}

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(windows)]
mod app {
    use hampa::logic::*;
    use hampa::store::*;
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tao::dpi::{LogicalPosition, LogicalSize};
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
    use tao::window::WindowBuilder;
    use wry::{PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

    const CHROME_HTML: &str = include_str!("../ui/chrome.html");
    const HOME_HTML: &str = include_str!("../ui/home.html");
    const CHROME_H: f64 = 88.0;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Normal,
        Private,
        SekaliPakai,
    }
    impl Kind {
        fn as_str(&self) -> &'static str {
            match self {
                Kind::Normal => "normal",
                Kind::Private => "private",
                Kind::SekaliPakai => "sekali-pakai",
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
        last_active: Instant,
        zoom: f64,
    }

    #[derive(Clone)]
    struct Download {
        name: String,
        path: String,
        state: String,
    }

    enum UserEvent {
        Ipc(String),
        Nav(u64, String),
        Title(u64, String),
        Loaded(u64, String),
        NewWindow(String),
        DownloadStarted(String, String),
        DownloadDone(String, Option<String>, bool),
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
    fn local_dir() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Hampa")
    }
    fn downloads_dir() -> PathBuf {
        let base = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Downloads")
    }

    /// RAM privat proses sendiri + turunan WebView2-nya saja, MB.
    /// PrivateUsage (commit privat per proses), bukan WorkingSet:
    /// WorkingSet menghitung halaman shared (DLL WebView2/Chromium)
    /// berulang di tiap proses turunan sehingga angka membengkak
    /// jauh di atas pemakaian nyata. Proses msedgewebview2 milik
    /// aplikasi lain tidak masuk karena bukan turunan proses ini.
    fn ram_mb() -> u64 {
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
                return 0;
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
            total / (1024 * 1024)
        }
    }

    fn shortcut_script(id: u64) -> String {
        format!(
            r#"(function(){{if(window.__hampaKeys)return;window.__hampaKeys=1;
document.addEventListener('keydown',function(e){{var k=(e.key||'').toLowerCase();var c=null;
if(e.ctrlKey&&e.shiftKey&&k==='e')c='newSekaliPakai';else if(e.ctrlKey&&e.shiftKey&&k==='n')c='newPrivate';
else if(e.ctrlKey&&e.shiftKey&&k==='t')c='reopen';else if(e.ctrlKey&&e.shiftKey&&k==='o')c='bookmarks';
else if(e.ctrlKey&&k==='t')c='new';else if(e.ctrlKey&&k==='w')c='close';
else if(e.ctrlKey&&k==='tab')c=e.shiftKey?'cyclePrev':'cycle';
else if(e.ctrlKey&&k==='l')c='addr';else if(e.ctrlKey&&k==='d')c='bookmark';
else if(e.ctrlKey&&k==='h')c='history';else if(e.ctrlKey&&k==='j')c='downloads';
else if(e.ctrlKey&&k==='f')c='find';else if(e.ctrlKey&&k==='p')c='print';
else if(e.key==='F11')c='fullscreen';
if(c){{e.preventDefault();e.stopPropagation();
window.ipc.postMessage(JSON.stringify({{src:'tab',id:{id},cmd:'shortcut',action:c}}));}}}},true);}})();"#
        )
    }

    struct App {
        store: Store,
        tabs: Vec<Tab>,
        active: usize,
        next_id: u64,
        chrome_h: f64,
        overlay: bool,
        ram: u64,
        downloads: Vec<Download>,
        closed: Vec<(String, String)>,
        proxy: EventLoopProxy<UserEvent>,
        shared_ctx: Option<WebContext>,
    }

    impl App {
        fn content_rect(&self, w: f64, h: f64) -> Rect {
            Rect {
                position: LogicalPosition::new(0.0, self.chrome_h).into(),
                size: LogicalSize::new(w, (h - self.chrome_h).max(50.0)).into(),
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
        ) -> (Option<WebView>, Option<WebContext>, Option<PathBuf>) {
            let proxy = self.proxy.clone();
            let proxy2 = self.proxy.clone();
            let proxy3 = self.proxy.clone();
            let proxy4 = self.proxy.clone();
            let proxy5 = self.proxy.clone();
            let proxy6 = self.proxy.clone();
            let adblock = self.store.settings.adblock;
            let args = self.store.settings.browser_args();
            let dl_dir = downloads_dir();

            let (mut ctx_owned, data_dir) = match kind {
                Kind::Normal => (None, None),
                Kind::Private => (None, None),
                Kind::SekaliPakai => {
                    let dir = local_dir().join(format!("sekali-pakai-{id}"));
                    let _ = std::fs::create_dir_all(&dir);
                    (Some(WebContext::new(Some(dir.clone()))), Some(dir))
                }
            };
            // Satu environment bersama: chrome UI, tab normal, dan tab
            // privat (incognito di folder yang sama) berbagi satu grup
            // proses WebView2. Sekali Pakai tetap folder sendiri per tab
            // karena wry tidak mengekspos nama profil; grup prosesnya
            // hanya hidup selama tab itu bangun.
            if self.shared_ctx.is_none() {
                let dir = local_dir().join("WebView2");
                let _ = std::fs::create_dir_all(&dir);
                self.shared_ctx = Some(WebContext::new(Some(dir)));
            }
            let rect = self.content_rect(w, h);
            let ctx_ref: &mut WebContext = match kind {
                Kind::Normal | Kind::Private => self.shared_ctx.as_mut().expect("ctx"),
                Kind::SekaliPakai => ctx_owned.as_mut().expect("ctx"),
            };

            let mut builder = WebViewBuilder::new_with_web_context(ctx_ref)
                .with_bounds(rect)
                .with_visible(true)
                .with_clipboard(true)
                .with_hotkeys_zoom(true)
                .with_incognito(kind == Kind::Private)
                .with_initialization_script(shortcut_script(id))
                .with_ipc_handler(move |req| {
                    let _ = proxy.send_event(UserEvent::Ipc(req.body().clone()));
                })
                .with_navigation_handler(move |url| {
                    let _ = proxy2.send_event(UserEvent::Nav(id, url.clone()));
                    if url.starts_with("hampa:") {
                        return false;
                    }
                    if adblock && is_blocked_url(&url) {
                        return false;
                    }
                    url.starts_with("http://")
                        || url.starts_with("https://")
                        || url.starts_with("about:")
                        || url.starts_with("file:")
                        || url.starts_with("data:")
                })
                .with_document_title_changed_handler(move |title| {
                    let _ = proxy3.send_event(UserEvent::Title(id, title));
                })
                .with_on_page_load_handler(move |event, url| {
                    if matches!(event, PageLoadEvent::Finished) {
                        let _ = proxy4.send_event(UserEvent::Loaded(id, url));
                    }
                })
                .with_new_window_req_handler(move |url, _features| {
                    let _ = proxy5.send_event(UserEvent::NewWindow(url));
                    wry::NewWindowResponse::Deny
                })
                .with_download_started_handler(move |url, path| {
                    let name = url
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("unduhan")
                        .split(['?', '#'])
                        .next()
                        .unwrap_or("unduhan")
                        .to_string();
                    let dest = dl_dir.join(&name);
                    *path = dest.clone();
                    let _ = proxy6.send_event(UserEvent::DownloadStarted(
                        name,
                        dest.to_string_lossy().into_owned(),
                    ));
                    true
                });
            // handler selesai unduhan butuh proxy sendiri
            let proxy7 = self.proxy.clone();
            builder = builder.with_download_completed_handler(move |url, path, ok| {
                let _ = proxy7.send_event(UserEvent::DownloadDone(
                    url,
                    path.map(|p| p.to_string_lossy().into_owned()),
                    ok,
                ));
            });
            builder = builder.with_additional_browser_args(args);
            if url == HOME_URL {
                builder = builder.with_html(HOME_HTML);
            } else {
                builder = builder.with_url(url);
            }
            match builder.build_as_child(window) {
                Ok(view) => (Some(view), ctx_owned, data_dir),
                Err(e) => {
                    eprintln!("gagal buat webview tab {id}: {e}");
                    (None, ctx_owned, data_dir)
                }
            }
        }
    }

    impl App {
        fn new_tab(
            &mut self,
            window: &tao::window::Window,
            kind: Kind,
            url: &str,
            w: f64,
            h: f64,
            activate: bool,
        ) {
            let id = self.next_id;
            self.next_id += 1;
            let (view, ctx, data_dir) = if activate || self.tabs.is_empty() {
                self.make_view(window, id, kind, url, w, h)
            } else {
                // tab latar: tidur sejak lahir, bangun saat diklik
                (None, None, None)
            };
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
                last_active: Instant::now(),
                zoom: 1.0,
            });
            if activate || self.tabs.len() == 1 {
                self.active = self.tabs.len() - 1;
                self.layout(window, w, h);
            }
            self.save_session();
        }

        fn layout(&mut self, window: &tao::window::Window, w: f64, h: f64) {
            let rect = self.content_rect(w, h);
            for (i, tab) in self.tabs.iter().enumerate() {
                if let Some(view) = &tab.view {
                    let _ = view.set_visible(i == self.active);
                    if i == self.active {
                        let _ = view.set_bounds(rect);
                    }
                }
            }
            let _ = window;
        }

        fn activate(&mut self, window: &tao::window::Window, index: usize, w: f64, h: f64) {
            if index >= self.tabs.len() {
                return;
            }
            self.active = index;
            self.tabs[index].last_active = Instant::now();
            if self.tabs[index].view.is_none() {
                let (id, kind, url) = {
                    let t = &self.tabs[index];
                    (t.id, t.kind, t.url.clone())
                };
                let (view, ctx, data_dir) = self.make_view(window, id, kind, &url, w, h);
                let tab = &mut self.tabs[index];
                tab.view = view;
                if tab.ctx.is_none() {
                    tab.ctx = ctx;
                }
                if tab.data_dir.is_none() {
                    tab.data_dir = data_dir;
                }
                if let Some(view) = &tab.view {
                    let _ = view.zoom(tab.zoom);
                }
            }
            self.layout(window, w, h);
            if let Some(view) = &self.tabs[index].view {
                let _ = view.focus();
            }
            self.save_session();
        }

        fn close_tab(&mut self, window: &tao::window::Window, index: usize, w: f64, h: f64) {
            if index >= self.tabs.len() {
                return;
            }
            let tab = self.tabs.remove(index);
            if tab.kind == Kind::Normal && tab.url != HOME_URL {
                self.closed.push((tab.title.clone(), tab.url.clone()));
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

        fn sleep_tab(&mut self, index: usize) {
            if index == self.active || index >= self.tabs.len() {
                return;
            }
            let tab = &mut self.tabs[index];
            if tab.view.is_some() {
                if let Some(view) = &tab.view {
                    if let Ok(url) = view.url() {
                        if !url.is_empty() && !url.starts_with("about:") {
                            tab.url = canonical_url(&url);
                        }
                    }
                }
                tab.view = None; // drop: renderer WebView2 mati, RAM bebas
            }
        }

        fn sleep_others(&mut self) {
            for i in 0..self.tabs.len() {
                self.sleep_tab(i);
            }
        }

        fn navigate_active(&mut self, window: &tao::window::Window, input: &str, w: f64, h: f64) {
            let url = normalize_input(input);
            let index = self.active;
            if self.tabs[index].view.is_none() {
                self.tabs[index].url = url;
                self.activate(window, index, w, h);
                return;
            }
            self.tabs[index].url = url.clone();
            if let Some(view) = &self.tabs[index].view {
                if url == HOME_URL {
                    let _ = view.load_html(HOME_HTML);
                    self.tabs[index].title = "Tab baru".into();
                } else {
                    let _ = view.load_url(&url);
                }
            }
            self.save_session();
        }

        fn save_session(&mut self) {
            self.store.session = Session {
                tabs: self
                    .tabs
                    .iter()
                    .filter(|t| t.kind == Kind::Normal)
                    .map(|t| SessionTab {
                        title: t.title.clone(),
                        url: canonical_url(&t.url),
                    })
                    .collect(),
                active: self.active.min(self.tabs.len().saturating_sub(1)),
            };
            self.store.save_session();
        }

        fn state_json(&self) -> Value {
            let now = now_unix();
            let tabs: Vec<Value> = self
                .tabs
                .iter()
                .map(|t| {
                    json!({
                        "id": t.id,
                        "title": t.title,
                        "url": display_url(&t.url),
                        "kind": t.kind.as_str(),
                        "sleeping": t.view.is_none(),
                        "sekaliPakaiLeft": if t.kind == Kind::SekaliPakai {
                            Some(sekali_pakai_remaining_secs(t.created, now, self.store.settings.sekali_pakai_minutes))
                        } else { None },
                    })
                })
                .collect();
            let active_tab = self.tabs.get(self.active);
            json!({
                "tabs": tabs,
                "active": self.active,
                "url": active_tab.map(|t| display_url(&t.url)).unwrap_or_default(),
                "title": active_tab.map(|t| t.title.clone()).unwrap_or_default(),
                "ramMb": self.ram,
                "accent": self.store.settings.accent(),
                "settings": self.store.settings,
                "bookmarks": self.store.bookmarks,
                "history": self.store.history,
                "bookmarked": active_tab.map(|t| self.store.is_bookmarked(&t.url)).unwrap_or(false),
                "zoom": active_tab.map(|t| t.zoom).unwrap_or(1.0),
                "downloads": self.downloads.iter().map(|d| json!({
                    "name": d.name, "path": d.path, "state": d.state
                })).collect::<Vec<_>>(),
            })
        }

        fn push_state(&self, chrome: &WebView) {
            let js = format!(
                "window.__hampaState && window.__hampaState({})",
                self.state_json()
            );
            let _ = chrome.evaluate_script(&js);
            // beranda aktif: perbarui angka dashboard kerja
            if let Some(tab) = self.tabs.get(self.active) {
                if tab.url == HOME_URL {
                    if let Some(view) = &tab.view {
                        let data = json!({
                            "ramMb": self.ram,
                            "ramLimitMb": self.store.settings.memory_limit_mb,
                            "ramRatio": ram_ratio(self.ram, self.store.settings.memory_limit_mb),
                            "totalTabs": self.tabs.len(),
                            "sleepingTabs": self.tabs.iter().filter(|t| t.view.is_none()).count(),
                            "dark": self.store.settings.dark,
                            "lang": self.store.settings.lang,
                        });
                        let _ = view.evaluate_script(&format!(
                            "window.__hampaHome && window.__hampaHome({data})"
                        ));
                    }
                }
            }
        }

        fn apply_setting(&mut self, key: &str, value: &Value) {
            let s = &mut self.store.settings;
            match key {
                "dark" => s.dark = value.as_bool().unwrap_or(true),
                "lang" => s.lang = value.as_str().unwrap_or("id").into(),
                "memory_limit_mb" => s.memory_limit_mb = value.as_u64().unwrap_or(1536),
                "sekali_pakai_minutes" => s.sekali_pakai_minutes = value.as_u64().unwrap_or(15),
                "dns" => s.dns = value.as_str().unwrap_or("system").into(),
                "dns_custom" => s.dns_custom = value.as_str().unwrap_or("").into(),
                "adblock" => s.adblock = value.as_bool().unwrap_or(true),
                "idle_sleep_minutes" => {
                    s.idle_sleep_minutes = value.as_u64().unwrap_or(10)
                }
                _ => return,
            }
            self.store.settings = self.store.settings.clone().sanitized();
            self.store.save_settings();
        }
    }

    pub fn run() {
        let store = Store::load(app_dir());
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
                return;
            }
        };
        let size = window.inner_size();
        let scale = window.scale_factor();
        let (mut win_w, mut win_h) = (
            size.width as f64 / scale,
            size.height as f64 / scale,
        );

        let chrome_proxy = proxy.clone();
        let mut shared_ctx = {
            let dir = local_dir().join("WebView2");
            let _ = std::fs::create_dir_all(&dir);
            WebContext::new(Some(dir))
        };
        let chrome = match WebViewBuilder::new_with_web_context(&mut shared_ctx)
            .with_additional_browser_args(store.settings.browser_args())
            .with_transparent(true)
            .with_bounds(Rect {
                position: LogicalPosition::new(0.0, 0.0).into(),
                size: LogicalSize::new(win_w, CHROME_H).into(),
            })
            .with_html(CHROME_HTML)
            .with_ipc_handler(move |req| {
                let _ = chrome_proxy.send_event(UserEvent::Ipc(req.body().clone()));
            })
            .build_as_child(&window)
        {
            Ok(v) => v,
            Err(e) => {
                eprintln!("gagal buat chrome webview (WebView2 ada?): {e}");
                return;
            }
        };

        let mut app = App {
            store,
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            chrome_h: CHROME_H,
            overlay: false,
            ram: 0,
            downloads: Vec::new(),
            closed: Vec::new(),
            proxy: proxy.clone(),
            shared_ctx: Some(shared_ctx),
        };

        // session restore: tab normal kemarin, sisanya tidur
        let restored = app.store.session.tabs.clone();
        if restored.is_empty() {
            app.new_tab(&window, Kind::Normal, HOME_URL, win_w, win_h, true);
        } else {
            let active_want = app.store.session.active.min(restored.len() - 1);
            for (i, t) in restored.iter().take(20).enumerate() {
                app.new_tab(&window, Kind::Normal, &canonical_url(&t.url), win_w, win_h, i == active_want);
                if let Some(tab) = app.tabs.last_mut() {
                    if !t.title.is_empty() {
                        tab.title = t.title.clone();
                    }
                }
            }
            app.activate(&window, active_want, win_w, win_h);
        }
        app.ram = ram_mb();
        app.push_state(&chrome);

        let mut last_tick = Instant::now();
        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(500));
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    app.save_session();
                    *control_flow = ControlFlow::Exit;
                }
                Event::WindowEvent {
                    event: WindowEvent::Resized(size),
                    ..
                } => {
                    let scale = window.scale_factor();
                    win_w = size.width as f64 / scale;
                    win_h = size.height as f64 / scale;
                    let chrome_bounds_h = if app.overlay { win_h } else { app.chrome_h };
                    let _ = chrome.set_bounds(Rect {
                        position: LogicalPosition::new(0.0, 0.0).into(),
                        size: LogicalSize::new(win_w, chrome_bounds_h).into(),
                    });
                    app.layout(&window, win_w, win_h);
                }
                Event::UserEvent(ev) => {
                    handle_event(&mut app, &window, &chrome, ev, win_w, win_h);
                    app.push_state(&chrome);
                }
                Event::MainEventsCleared => {
                    if last_tick.elapsed() >= Duration::from_secs(1) {
                        last_tick = Instant::now();
                        app.ram = ram_mb();
                        // tab sekali pakai kedaluwarsa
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
                                        app.store.settings.sekali_pakai_minutes,
                                    )
                            })
                            .map(|(i, _)| i)
                            .collect();
                        for i in expired.into_iter().rev() {
                            app.close_tab(&window, i, win_w, win_h);
                        }
                        // tidur otomatis: idle / RAM lewat batas
                        let limit = app.store.settings.memory_limit_mb;
                        let idle_limit = app.store.settings.idle_sleep_minutes;
                        for i in 0..app.tabs.len() {
                            let idle = app.tabs[i].last_active.elapsed().as_secs();
                            if app.tabs[i].view.is_some()
                                && should_sleep(
                                    i == app.active,
                                    idle,
                                    idle_limit,
                                    app.ram,
                                    limit,
                                )
                            {
                                app.sleep_tab(i);
                            }
                        }
                        // batas tab bangun: maks 3 WebView hidup
                        let awake: Vec<(usize, u64)> = app.tabs.iter().enumerate()
                            .filter(|(_, t)| t.view.is_some())
                            .map(|(i, t)| (i, t.last_active.elapsed().as_secs()))
                            .collect();
                        for i in tabs_to_sleep(&awake, app.active, 3) {
                            app.sleep_tab(i);
                        }
                        app.push_state(&chrome);
                    }
                }
                _ => {}
            }
        });
    }

    fn handle_event(
        app: &mut App,
        window: &tao::window::Window,
        chrome: &WebView,
        ev: UserEvent,
        w: f64,
        h: f64,
    ) {
        match ev {
            UserEvent::Nav(id, url) => {
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) {
                    if url.starts_with("about:") {
                        // abaikan
                    } else if tab.url == HOME_URL && url.starts_with("data:") {
                        // load_html beranda: tetap hampa://beranda
                    } else {
                        tab.url = canonical_url(&url);
                    }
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
                let found = app
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| (t.kind, t.title.clone()));
                if let Some((kind, title)) = found {
                    if kind == Kind::Normal
                        && (url.starts_with("http://")
                            || url.starts_with("https://")
                            || url.starts_with("file:"))
                    {
                        app.store.add_history(&title, &url, now_unix());
                        app.store.save_history();
                    }
                }
                app.save_session();
            }
            UserEvent::NewWindow(url) => {
                app.new_tab(window, Kind::Normal, &normalize_input(&url), w, h, true);
            }
            UserEvent::DownloadStarted(name, path) => {
                app.downloads.push(Download {
                    name,
                    path,
                    state: "jalan".into(),
                });
            }
            UserEvent::DownloadDone(_url, path, ok) => {
                if let Some(d) = app
                    .downloads
                    .iter_mut()
                    .rev()
                    .find(|d| d.state == "jalan")
                {
                    d.state = if ok { "selesai".into() } else { "gagal".into() };
                    if let Some(p) = path {
                        d.path = p;
                    }
                }
            }
            UserEvent::Ipc(body) => {
                let Ok(v) = serde_json::from_str::<Value>(&body) else {
                    return;
                };
                handle_ipc(app, window, chrome, &v, w, h);
            }
        }
    }

    fn handle_ipc(
        app: &mut App,
        window: &tao::window::Window,
        chrome: &WebView,
        v: &Value,
        w: f64,
        h: f64,
    ) {
        let cmd = v.get("cmd").and_then(|c| c.as_str()).unwrap_or("");
        match cmd {
            "ready" | "homeReady" => {}
            "panel" => {
                app.overlay = v.get("overlay").and_then(|x| x.as_bool()).unwrap_or(false);
                if app.overlay {
                    // Modal di atas konten: chrome webview sepenuh
                    // jendela (transparan), konten tidak digeser.
                    app.chrome_h = CHROME_H;
                    let _ = chrome.set_bounds(Rect {
                        position: LogicalPosition::new(0.0, 0.0).into(),
                        size: LogicalSize::new(w, h).into(),
                    });
                } else {
                    app.chrome_h = v
                        .get("height")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(CHROME_H)
                        .clamp(CHROME_H, h - 120.0);
                    let _ = chrome.set_bounds(Rect {
                        position: LogicalPosition::new(0.0, 0.0).into(),
                        size: LogicalSize::new(w, app.chrome_h).into(),
                    });
                }
                app.layout(window, w, h);
            }
            "new" => {
                let kind = match v.get("kind").and_then(|k| k.as_str()) {
                    Some("sekali-pakai") => Kind::SekaliPakai,
                    Some("private") => Kind::Private,
                    _ => Kind::Normal,
                };
                app.new_tab(window, kind, HOME_URL, w, h, true);
            }
            "activate" => {
                if let Some(i) = v.get("index").and_then(|x| x.as_u64()) {
                    app.activate(window, i as usize, w, h);
                }
            }
            "close" => {
                if let Some(i) = v.get("index").and_then(|x| x.as_u64()) {
                    app.close_tab(window, i as usize, w, h);
                }
            }
            "closeActive" => {
                let i = app.active;
                app.close_tab(window, i, w, h);
            }
            "cycle" => {
                let dir = v.get("dir").and_then(|x| x.as_i64()).unwrap_or(1);
                let n = app.tabs.len() as i64;
                if n > 0 {
                    let next = (app.active as i64 + dir).rem_euclid(n) as usize;
                    app.activate(window, next, w, h);
                }
            }
            "navigate" => {
                if let Some(url) = v.get("url").and_then(|x| x.as_str()) {
                    app.navigate_active(window, url, w, h);
                }
            }
            "back" => {
                if let Some(view) = app.tabs.get(app.active).and_then(|t| t.view.as_ref()) {
                    let _ = view.go_back();
                }
            }
            "forward" => {
                if let Some(view) = app.tabs.get(app.active).and_then(|t| t.view.as_ref()) {
                    let _ = view.go_forward();
                }
            }
            "reload" => {
                if let Some(tab) = app.tabs.get(app.active) {
                    if tab.url == HOME_URL {
                        if let Some(view) = &tab.view {
                            let _ = view.load_html(HOME_HTML);
                        }
                    } else if let Some(view) = &tab.view {
                        let _ = view.reload();
                    }
                }
            }
            "bookmark" => {
                if let Some(tab) = app.tabs.get(app.active) {
                    let (title, url) = (tab.title.clone(), tab.url.clone());
                    if url != HOME_URL {
                        app.store.toggle_bookmark(&title, &url);
                        app.store.save_bookmarks();
                    }
                }
            }
            "importBookmarks" => {
                if let Some(html) = v.get("html").and_then(|x| x.as_str()) {
                    // File ekspor raksasa ditolak sebagian: parser
                    // sendiri sudah membatasi jumlah bookmark.
                    if html.len() <= 4_000_000 {
                        app.store.import_bookmarks(html);
                    }
                }
            }
            "sleepOthers" => app.sleep_others(),
            "find" => {
                let q = v.get("q").and_then(|x| x.as_str()).unwrap_or("");
                if let Some(view) = app.tabs.get(app.active).and_then(|t| t.view.as_ref()) {
                    let js = format!(
                        "window.find({})",
                        serde_json::to_string(q).unwrap_or_else(|_| "\"\"".into())
                    );
                    let _ = view.evaluate_script(&js);
                }
            }
            "setting" => {
                if let (Some(key), Some(value)) = (
                    v.get("key").and_then(|x| x.as_str()),
                    v.get("value"),
                ) {
                    app.apply_setting(key, value);
                }
            }
            "menu" => {
                let action = v.get("action").and_then(|x| x.as_str()).unwrap_or("");
                menu_action(app, window, chrome, action, w, h);
            }
            "shortcut" => {
                let action = v.get("action").and_then(|x| x.as_str()).unwrap_or("");
                shortcut_action(app, window, chrome, action, w, h);
            }
            _ => {}
        }
    }

    fn menu_action(
        app: &mut App,
        window: &tao::window::Window,
        chrome: &WebView,
        action: &str,
        w: f64,
        h: f64,
    ) {
        match action {
            "newSekaliPakai" => app.new_tab(window, Kind::SekaliPakai, HOME_URL, w, h, true),
            "newPriv" => app.new_tab(window, Kind::Private, HOME_URL, w, h, true),
            "sleepOthers" => app.sleep_others(),
            "print" => {
                if let Some(view) = app.tabs.get(app.active).and_then(|t| t.view.as_ref()) {
                    let _ = view.print();
                }
            }
            "zoomIn" | "zoomOut" | "zoomReset" => {
                if let Some(tab) = app.tabs.get_mut(app.active) {
                    tab.zoom = match action {
                        "zoomIn" => (tab.zoom + 0.1).min(3.0),
                        "zoomOut" => (tab.zoom - 0.1).max(0.3),
                        _ => 1.0,
                    };
                    let zoom = tab.zoom;
                    if let Some(view) = &tab.view {
                        let _ = view.zoom(zoom);
                    }
                }
            }
            _ => {
                let _ = chrome;
            }
        }
    }

    fn shortcut_action(
        app: &mut App,
        window: &tao::window::Window,
        chrome: &WebView,
        action: &str,
        w: f64,
        h: f64,
    ) {
        match action {
            "new" => app.new_tab(window, Kind::Normal, HOME_URL, w, h, true),
            "newSekaliPakai" => app.new_tab(window, Kind::SekaliPakai, HOME_URL, w, h, true),
            "newPrivate" => app.new_tab(window, Kind::Private, HOME_URL, w, h, true),
            "close" => {
                let i = app.active;
                app.close_tab(window, i, w, h);
            }
            "cycle" | "cyclePrev" => {
                let dir: i64 = if action == "cycle" { 1 } else { -1 };
                let n = app.tabs.len() as i64;
                if n > 0 {
                    let next = (app.active as i64 + dir).rem_euclid(n) as usize;
                    app.activate(window, next, w, h);
                }
            }
            "reopen" => {
                if let Some((_title, url)) = app.closed.pop() {
                    app.new_tab(window, Kind::Normal, &url, w, h, true);
                }
            }
            "addr" => {
                let _ = chrome.focus();
                let _ = chrome.evaluate_script(
                    "window.__hampaFocusAddr && window.__hampaFocusAddr()",
                );
            }
            "bookmark" => {
                if let Some(tab) = app.tabs.get(app.active) {
                    let (title, url) = (tab.title.clone(), tab.url.clone());
                    if url != HOME_URL {
                        app.store.toggle_bookmark(&title, &url);
                        app.store.save_bookmarks();
                    }
                }
            }
            "history" => {
                let _ = chrome.evaluate_script(
                    "window.__hampaOpenPanel && window.__hampaOpenPanel('history',520)",
                );
            }
            "bookmarks" => {
                let _ = chrome.evaluate_script(
                    "window.__hampaOpenPanel && window.__hampaOpenPanel('bookmarks',520)",
                );
            }
            "downloads" => {
                let _ = chrome.evaluate_script(
                    "window.__hampaOpenPanel && window.__hampaOpenPanel('downloads',420)",
                );
            }
            "find" => {
                let _ = chrome.evaluate_script("window.__hampaFind && window.__hampaFind()");
            }
            "print" => menu_action(app, window, chrome, "print", w, h),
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
