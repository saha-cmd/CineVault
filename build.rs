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
        let resource_obj = std::path::PathBuf::from(out_dir).join("resource.o");
        if resource_obj.exists() {
            println!("cargo:rustc-link-arg-bin=cinevault={}", resource_obj.display());
        }
    }
}

#[cfg(not(windows))]
fn main() {}
