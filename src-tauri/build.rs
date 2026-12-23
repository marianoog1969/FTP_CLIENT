fn main() {
    // DLL oficial de Microsoft, solo para las compilaciones con MinGW (véase webview_loader.rs).
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-env=WEBVIEW2_LOADER={dir}/vendor/WebView2Loader.dll");
    println!("cargo:rerun-if-changed=vendor/WebView2Loader.dll");
    tauri_build::build()
}
