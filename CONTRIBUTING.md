# Contributing to Rust Space

Thank you for your interest in contributing to **Rust Space**! Whether you are reporting a bug, proposing a feature, improving documentation, or submitting code, your help is welcome.

## Prerequisites

Rust Space targets **Windows x64** (`x86_64-pc-windows-msvc`):

- **Rust**: `1.95` or newer (`rustup toolchain install 1.95`) with `rustfmt` and `clippy` components.
- **Visual Studio Build Tools**: Install **Desktop development with C++** (MSVC linker + Windows SDK).
- **.NET 6 Runtime** *(optional, required only to build the `.msi` installer via WiX v6)*.

## Development Setup

```powershell
git clone https://github.com/Aekkalak667/rust-space.git
cd rust-space

# Run in debug or release mode
cargo run --locked
cargo build --release --locked
.\target\release\rust-space.exe
```

To launch quietly in the system tray (the same way Windows Startup launches it):

```powershell
.\target\release\rust-space.exe --background
```

## Code Style & Verification Checklist

Before opening a pull request, please verify all checks pass locally with `--locked` so `Cargo.lock` stays deterministic:

```powershell
# 1. Check formatting (Rust Edition 2024)
cargo fmt --all -- --check

# 2. Lint with Clippy (warnings are denied in CI)
cargo clippy --tests --locked -- -D warnings

# 3. Run unit & integration tests
cargo test --release --locked
```

### Live Windows Session Tests

Tests marked `#[ignore]` interact with the active Windows Desktop Shell and wallpaper state. Run them manually in an interactive Windows desktop session when modifying `src/desktop.rs`, `src/native.rs`, or `src/wallpaper.rs`:

```powershell
cargo test --release --locked -- --ignored
```

### Building the Windows Installer (`.msi`)

```powershell
.\installer\build.ps1
```

Outputs `target\installer\RustSpace-x64.msi` and `target\installer\RustSpace-x64.msi.sha256`.

## Codebase Map

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Application entry point, Slint window lifecycle, UI callbacks, tray & hotkey event loop |
| `src/desktop.rs` | Desktop item discovery, Shell icons, thumbnails, file operations, clipboard, Drag & Drop, Live Sync |
| `src/native.rs` | Low-level Win32 APIs: tray icon, global hotkey window, `IContextMenu`, safe desktop icon hiding, autorun |
| `src/catalog.rs` | Category definitions, custom memberships, extension rules, sorting, and ranked search |
| `src/panel_model.rs` | View-model projection between desktop catalog state and Slint UI models |
| `src/preferences.rs` | Versioned JSON preferences, atomic writes, and validation in `%LOCALAPPDATA%\RustSpace` |
| `src/theme.rs` | Graphite, Glass (wallpaper-adaptive), and Ivory color palettes |
| `src/wallpaper.rs` | Built-in and imported JPEG/PNG/WebP wallpapers and Windows desktop wallpaper application |
| `src/hotkey.rs` | Global hotkey parsing, validation, and Win32 modifier/virtual-key mapping |
| `src/icon_treatment.rs` | White-halo reduction and icon framing helpers |
| `ui/*.slint` | Slint declarative UI (`panel.slint`, `settings.slint`, `categories.slint`, `controls.slint`, `artwork.slint`) |
| `build.rs` | Slint UI compilation and Windows `.exe` icon resource embedding |
| `installer/` | WiX v6 `.wxs` installer definition and PowerShell build/signing script |

## Pull Request Guidelines

1. Keep pull requests focused on a single feature or bug fix.
2. Preserve bilingual UI copy (**Thai + English**) whenever adding or modifying user-facing strings in `ui/*.slint` or `src/`.
3. Do not introduce unnecessary external dependencies or modify `Cargo.lock` unless a dependency change is intentional and discussed.
4. Include unit tests for logic changes and note manual verification steps for Win32/UI behavior.
5. Fill out the pull request template clearly and link any related issue.
