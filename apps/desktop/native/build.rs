//! Embeds the Windows executable icon and version resource.
//!
//! GPUI's `WindowOptions::icon` is X11-only, so on Windows the application icon
//! is carried by the executable's resource table instead. The icon file is the
//! shared OpenAgent icon, kept in this crate's `assets/icons/`.

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_owned());
        let icon = std::path::Path::new(&manifest_dir)
            .join("assets")
            .join("icons")
            .join("icon.ico");
        if !icon.is_file() {
            println!(
                "cargo:warning=Windows icon not found at {}; building without an icon resource",
                icon.display()
            );
            return;
        }

        let mut resource = tauri_winres::WindowsResource::new();
        resource.set_icon(&icon.to_string_lossy());
        resource.set("ProductName", "OpenAgent");
        resource.set("FileDescription", "OpenAgent desktop shell (GPUI Kit)");
        resource.set("CompanyName", "OpenAgent Contributors");
        resource.set("OriginalFilename", "openagent-native.exe");
        if let Err(error) = resource.compile() {
            panic!("failed to compile the Windows resource for openagent-native: {error}");
        }
    }
}
