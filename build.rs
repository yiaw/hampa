//! Tanam ikon + info versi ke hampa.exe sebagai resource
//! Windows. Tanpa ini Explorer, shortcut, taskbar, dan
//! Alt-Tab menampilkan ikon default Windows, termasuk buat
//! orang yang mengunduh rilis publik.
//!
//! Ikon sumber: assets/hampa.ico (multi-ukuran 16-256,
//! digambar dari assets/logo.svg).

fn main() {
    println!("cargo:rerun-if-changed=assets/hampa.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/hampa.ico");
        res.set("ProductName", "Hampa");
        res.set("FileDescription", "Hampa - lightweight Windows browser");
        res.set("CompanyName", "yiaw");
        res.set("LegalCopyright", "MIT License");
        if let Err(e) = res.compile() {
            // Ikon bukan hiasan: gagal menanamnya berarti
            // rilis kembali berikon default. Gagal keras
            // lebih baik daripada rilis diam-diam salah.
            panic!("gagal menanam ikon hampa.exe: {e}");
        }
    }
}
