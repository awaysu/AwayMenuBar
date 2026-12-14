use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    // 內嵌 manifest：啟用 Common Controls v6（視覺樣式）與 Per-Monitor V2 DPI
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest(new_manifest("AwayMenuBar")).expect("unable to embed manifest");
        // 程式圖示與版本資訊
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "AwayMenuBar");
        res.set("FileDescription", "AwayMenuBar");
        res.compile().expect("unable to embed icon");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
