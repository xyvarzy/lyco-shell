fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/icon.ico");
        if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
            let src_icon = std::path::Path::new(&manifest_dir)
                .join("..")
                .join("..")
                .join("assets")
                .join("icons")
                .join("icon.ico");
            let dst_icon = std::path::Path::new(&manifest_dir)
                .join("icons")
                .join("icon.ico");
            if src_icon.is_file() {
                if let Err(err) = std::fs::copy(&src_icon, &dst_icon) {
                    println!(
                        "cargo:warning=Failed to sync icon from {} to {}: {err}",
                        src_icon.display(),
                        dst_icon.display()
                    );
                }
            }
        }
    }

    tauri_build::build()
}
