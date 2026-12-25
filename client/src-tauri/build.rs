fn main() {
    // Allow `cargo test` and `tauri dev` on a clean checkout without requiring a pre-built
    // `resources/litedesk-host.exe`. Release builds still strictly require the real binary
    // staged by `build-pc-client.ps1`.
    let is_release = std::env::var("PROFILE").as_deref() == Ok("release");
    let res_path = std::path::Path::new("resources/litedesk-host.exe");
    if !is_release && !res_path.exists() {
        if let Some(parent) = res_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(res_path, []);
    } else if is_release {
        let size = std::fs::metadata(res_path).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            panic!("Release build requires real resources/litedesk-host.exe (run build-pc-client.ps1)");
        }
    }
    tauri_build::build()
}
