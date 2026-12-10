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
    let resources = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/panel.slint", resources)
        .expect("compile the Rust Space interface");
}
