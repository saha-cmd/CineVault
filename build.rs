#[cfg(windows)]
fn main() {
    println!("cargo:rerun-if-changed=assets/cinevault.ico");
    let mut res = winres::WindowsResource::new();
    res.set_icon("assets/cinevault.ico");
    res.set("ProductName", "CineVault");
    res.set("FileDescription", "CineVault Desktop Media Gallery & Watchlist");
    res.compile().expect("Failed to compile Windows resources");

    // On x86_64-pc-windows-gnu, ld/lld skips unreferenced members in libresource.a;
    // pass resource.o directly so the .rsrc section (icon & VersionInfo) is preserved.
    if let Ok(out_dir) = std::env::var("OUT_DIR") {
        let out_path = std::path::PathBuf::from(&out_dir);
        let resource_obj = out_path.join("resource.o");
        if resource_obj.exists() {
            println!("cargo:rustc-link-arg-bin=cinevault={}", resource_obj.display());
        }

        // On non-MSVC Windows targets (e.g. x86_64-pc-windows-gnu), webview2-com-sys
        // links dynamically against WebView2Loader.dll instead of WebView2LoaderStatic.lib.
        // Stage WebView2Loader.dll into OUT_DIR so cinevault.exe embeds it directly and
        // never fails at startup with "WebView2Loader.dll was not found".
        let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
        if target_env != "msvc" {
            let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
                Ok("x86_64") => "x64",
                Ok("x86") => "x86",
                Ok("aarch64") => "arm64",
                _ => "x64",
            };
            let dll_src = find_webview2_loader_dll(&out_path, arch)
                .expect("Could not locate WebView2Loader.dll from webview2-com-sys build artifacts");
            println!("cargo:rerun-if-changed={}", dll_src.display());
            let dll_dst = out_path.join("WebView2Loader.dll");
            std::fs::copy(&dll_src, &dll_dst)
                .expect("Failed to copy WebView2Loader.dll into OUT_DIR");
        }
    }
}

#[cfg(windows)]
fn find_webview2_loader_dll(
    out_dir: &std::path::Path,
    arch: &str,
) -> Option<std::path::PathBuf> {
    // 1. Look inside target/<profile>/build/webview2-com-sys*/.../out/<arch>/WebView2Loader.dll
    if let Some(build_dir) = out_dir.parent().and_then(|p| p.parent()) {
        if let Ok(entries) = std::fs::read_dir(build_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if !name_str.starts_with("webview2-com-sys") {
                    continue;
                }
                let direct = entry
                    .path()
                    .join("out")
                    .join(arch)
                    .join("WebView2Loader.dll");
                if direct.is_file() {
                    return Some(direct);
                }
                if let Ok(sub_entries) = std::fs::read_dir(entry.path()) {
                    for sub in sub_entries.flatten() {
                        let nested = sub
                            .path()
                            .join("out")
                            .join(arch)
                            .join("WebView2Loader.dll");
                        if nested.is_file() {
                            return Some(nested);
                        }
                    }
                }
            }
        }
    }

    // 2. Fallback: search CARGO_HOME/registry/src/*/webview2-com-sys-*/<arch>/WebView2Loader.dll
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|p| std::path::PathBuf::from(p).join(".cargo"))
        })?;
    let registry_src = cargo_home.join("registry").join("src");
    if let Ok(registries) = std::fs::read_dir(registry_src) {
        for reg in registries.flatten() {
            if let Ok(crates) = std::fs::read_dir(reg.path()) {
                for crate_dir in crates.flatten() {
                    if crate_dir
                        .file_name()
                        .to_string_lossy()
                        .starts_with("webview2-com-sys-")
                    {
                        let candidate = crate_dir.path().join(arch).join("WebView2Loader.dll");
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn main() {}
