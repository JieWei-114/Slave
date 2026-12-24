fn main() {
    // only the app needs Tauri's part; the core and its tests build without it
    if std::env::var_os("CARGO_FEATURE_APP").is_some() {
        tauri_build::build();
    }
}
