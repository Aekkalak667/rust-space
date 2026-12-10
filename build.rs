use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RES_MEMORY_FLAGS: u16 = 0x1030; // MOVEABLE | PURE | DISCARDABLE
const LANG_EN_US: u16 = 0x0409;

fn parse_png_dimensions(png: &[u8]) -> (u8, u8) {
    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    assert!(
        png.len() >= 24 && png[..8] == PNG_SIGNATURE && &png[12..16] == b"IHDR",
        "ui/assets/rust-space.png must be a valid PNG with an IHDR chunk"
    );
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    assert!(
        (1..=256).contains(&width) && (1..=256).contains(&height),
        "icon PNG dimensions ({width}x{height}) must be between 1x1 and 256x256"
    );
    let ico_width = if width == 256 { 0 } else { width as u8 };
    let ico_height = if height == 256 { 0 } else { height as u8 };
    (ico_width, ico_height)
}

fn push_res_record(
    out: &mut Vec<u8>,
    res_type: u16,
    res_id: u16,
    memory_flags: u16,
    language_id: u16,
    data: &[u8],
) {
    let data_size = u32::try_from(data.len()).expect("resource payload fits in u32");
    let header_size: u32 = 32;
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&memory_flags.to_le_bytes());
    out.extend_from_slice(&language_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn write_icon_res(png_path: &Path, res_path: &Path) {
    let png = std::fs::read(png_path).expect("read ui/assets/rust-space.png");
    let (ico_width, ico_height) = parse_png_dimensions(&png);
    let png_len = u32::try_from(png.len()).expect("icon PNG fits in u32");

    let mut group_icon = Vec::with_capacity(20);
    group_icon.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    group_icon.extend_from_slice(&1u16.to_le_bytes()); // idType (1 = icon)
    group_icon.extend_from_slice(&1u16.to_le_bytes()); // idCount
    group_icon.push(ico_width);
    group_icon.push(ico_height);
    group_icon.push(0); // bColorCount
    group_icon.push(0); // bReserved
    group_icon.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
    group_icon.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
    group_icon.extend_from_slice(&png_len.to_le_bytes()); // dwBytesInRes
    group_icon.extend_from_slice(&1u16.to_le_bytes()); // nID (RT_ICON ordinal 1)

    let mut res = Vec::with_capacity(32 + 32 + png.len() + 3 + 32 + group_icon.len());
    // 32-byte empty header required by 32-bit Win32 .res format.
    push_res_record(&mut res, 0, 0, 0, 0, &[]);
    push_res_record(&mut res, RT_ICON, 1, RES_MEMORY_FLAGS, LANG_EN_US, &png);
    push_res_record(
        &mut res,
        RT_GROUP_ICON,
        1,
        RES_MEMORY_FLAGS,
        LANG_EN_US,
        &group_icon,
    );

    std::fs::write(res_path, &res).expect("write Win32 icon resource file");
}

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
    if std::env::var_os("CARGO_CFG_TARGET_OS").as_deref() == Some(OsStr::new("windows"))
        && std::env::var_os("CARGO_CFG_TARGET_ENV").as_deref() == Some(OsStr::new("msvc"))
    {
        let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set"));
        let res_path = out_dir.join("rust-space.res");
        write_icon_res(Path::new("ui/assets/rust-space.png"), &res_path);
        println!("cargo:rustc-link-arg-bin=rust-space={}", res_path.display());

        // Restrict implicit DLL dependency loading to System32 (LOAD_LIBRARY_SEARCH_SYSTEM32)
        // to harden per-user installs against DLL search-order hijacking.
        println!("cargo:rustc-link-arg-bin=rust-space=/DEPENDENTLOADFLAG:0x800");
    }
    let resources = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/panel.slint", resources)
        .expect("compile the Rust Space interface");
}
