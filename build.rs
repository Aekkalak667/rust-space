fn main() {
    for path in [
        "ui/panel.slint",
        "ui/controls.slint",
        "ui/settings.slint",
        "ui/categories.slint",
        "ui/artwork.slint",
        "ui/fonts/Anuphan.ttf",
        "ui/assets/rust-space.png",
        "ui/assets/wallpapers",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    if std::env::var_os("CARGO_CFG_TARGET_OS").as_deref() == Some(std::ffi::OsStr::new("windows"))
        && std::env::var_os("CARGO_CFG_TARGET_ENV").as_deref() == Some(std::ffi::OsStr::new("msvc"))
    {
        // Restrict implicit DLL dependency loading to System32 (LOAD_LIBRARY_SEARCH_SYSTEM32)
        // to harden per-user installs against DLL search-order hijacking.
        println!("cargo:rustc-link-arg-bin=rust-space=/DEPENDENTLOADFLAG:0x800");
    }
    let resources = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/panel.slint", resources)
        .expect("compile the Rust Space interface");
}
