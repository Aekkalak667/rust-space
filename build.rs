fn main() {
    println!("cargo:rerun-if-changed=ui/panel.slint");
    println!("cargo:rerun-if-changed=ui/fonts/Anuphan.ttf");
    slint_build::compile("ui/panel.slint").expect("compile the Desktop panel");
}
