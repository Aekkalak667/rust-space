<div align="center">
  <img src="ui/assets/rust-space.png" alt="Rust Space" width="72" />
  <h1>Rust Space for Windows</h1>
  <p><strong>A fast, native Windows desktop workspace and launcher built with Rust and Slint.</strong></p>

  <p>
    <a href="https://github.com/Aekkalak667/rust-space/actions/workflows/ci.yml"><img src="https://github.com/Aekkalak667/rust-space/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <a href="https://github.com/Aekkalak667/rust-space/releases/latest"><img src="https://img.shields.io/github/v/release/Aekkalak667/rust-space" alt="Latest Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License" /></a>
    <img src="https://img.shields.io/badge/platform-Windows%20x64-0078D6.svg" alt="Platform Windows x64" />
    <img src="https://img.shields.io/badge/rust-1.95%2B-orange.svg" alt="Rust 1.95+" />
  </p>

  <p><strong>English</strong> · <a href="README.th.md">ภาษาไทย</a></p>
</div>

---

## Overview & Why Rust Space

**Rust Space** turns your cluttered Windows Desktop into a clean, keyboard-first workspace and launcher. Summoned instantly with `Ctrl+Alt+Space` (or from the system tray), it reads real files, folders, shortcuts, and system items directly from the Windows Desktop Shell and presents them in a fast, customizable centered panel—without moving or altering your files on disk.

Built in native **Rust** with **Slint** and **Win32 Shell APIs**, Rust Space runs in **Ghost Mode** when idle in the system tray (~0.4–2 MB RAM, 0 MB GPU, ~0% CPU, with 90-second auto-hibernation of the UI process) while offering full desktop replacement workflows: Explorer-compatible clipboard, bidirectional Drag & Drop, native Windows `IContextMenu`, picture thumbnail cards, smart categories, and safe automatic desktop-icon hiding.

---

## Key Features

### Primary Desktop Replacement Mode
- **Familiar Selection & Launch**: Single-click to select (`Ctrl+Click` for multi-select) and double-click to open—or switch to single-click open in Settings.
- **Full File Operations**: Rename inline (`F2`), send to Recycle Bin (`Delete`), permanently delete with confirmation (`Shift+Delete`), create **New Folder** (`Ctrl+Shift+N`) or **New File**, and run as Administrator (`Ctrl+Shift+Enter`).
- **Windows Explorer Clipboard Sync**: `Ctrl+C`, `Ctrl+X`, and `Ctrl+V` interoperate directly with Windows Explorer.
- **Bidirectional Drag & Drop**: Drag items out of Rust Space into Explorer or other apps, and drop external files onto the panel to copy them to your Desktop (automatically filing them into the active custom category).
- **Live Desktop Sync**: Automatically refreshes the panel the moment files are added, renamed, or removed on your Desktop.
- **Safe Hide Windows Desktop Icons**: Optionally hide native Windows desktop icons while Rust Space is running for a distraction-free wallpaper—automatically restored when you exit, recover from a crash, or uninstall, and toggleable anytime from the system tray menu.

### Hybrid + Native Windows `IContextMenu`
- **Fast Built-In Tile Menu**: Right-click any item to Open, Rename, Copy, Cut, Delete, Open Containing Folder, Copy Path, Add/Move/Remove Category, toggle White-Halo Reduction, open Windows Properties, or launch **More Windows options**.
- **Native Windows Shell Menu**: Access the full native Windows `IContextMenu` directly via **More Windows options** or **`Shift+Right-Click`**.
- **Empty-Space Context Menu**: Right-click empty canvas space to create a New Folder, create a New File, Paste from clipboard, Refresh, or Open the Desktop folder in Explorer.

### Picture Thumbnail Cards
- Image files (PNG, JPEG, WebP, BMP, etc.) render as crisp, cropped thumbnail preview cards directly inside the grid so photos and design assets are recognizable at a glance.

### Themes, Typography & Wallpapers
- **3 Built-In Themes**: **Graphite** (default dark), **Glass** (translucent, wallpaper-accent-adaptive), and **Ivory** (warm light).
- **Curated & Custom Wallpapers**: Choose from built-in artwork or import your own JPEG, PNG, and WebP images (with easy deletion of imported images). Apply a wallpaper to the Rust Space panel and optionally set it as your Windows Desktop wallpaper separately.
- **Deep Personalization**: Bilingual **Thai / English** UI, selectable typography (including bundled **Anuphan**), adjustable text scale, icon styles, collapsible sidebar, panel sizes (**Compact / Standard / Wide**), motion toggle, auto-hide on blur, and customizable global hotkey.

### Smart Categories & Ranked Search
- Organize Desktop items into **custom categories** or **multi-extension rules** without touching their real locations on disk.
- Multi-select items to add, move, or remove from categories, or use **Add Items** inside a custom category to pick directly from your Desktop.
- Instant ranked search by filename or file extension, plus configurable sort ordering and quick category switching (`Ctrl+1`–`9`).

### Performance, Security & Updates
- **Ultra-Low-Resource Ghost Mode**: Single-binary dual-mode architecture runs a pure Win32 `--background` host (~0.4–2 MB idle RAM, 0 MB GPU, 0% idle CPU, zero OpenGL dependency) and spawns the Slint software-rendered `--panel` on demand, auto-hibernating 90 seconds after hiding (see [`docs/performance.md`](docs/performance.md)).
- Native Rust + Slint release binary with static CRT (`+crt-static`) and size-optimized LTO builds.
- Per-user installation with no Administrator elevation required, zero telemetry, atomic preference writes, bounded file parsing, and verified SHA-256 installer artifacts.
- **Daily GitHub Update Check & One-Click Verified MSI Updater**: Checks GitHub Releases at most once every 24 hours when the panel opens (zero background network traffic while hidden, configurable or manual in **Settings → General → Updates**). Downloads the MSI and `.sha256` sidecar over TLS 1.2+ WinHTTP (validating every redirect hop against trusted GitHub hosts), verifies SHA-256 via Windows CNG before launching the MSI upgrade, and safely restores desktop icons before exiting.

---

## Download & Installation

### Option 1: Interactive Installer (Recommended)

Download **`RustSpace-x64.msi`** (and optionally `RustSpace-x64.msi.sha256`) from [GitHub Releases](https://github.com/Aekkalak667/rust-space/releases/latest) and double-click it to launch the English **Rust Space Setup** wizard.

The wizard pre-selects three options by default (any can be unchecked before installing):
- **Start Rust Space with Windows (Recommended)** — starts quietly in the system tray (`--background`) on Windows sign-in.
- **Hide Windows desktop icons while Rust Space is running (Recommended)** — hides desktop icons while active and restores them automatically on exit or uninstall.
- **Create a Desktop shortcut** — adds a **Rust Space** shortcut icon on your Windows Desktop.

Rust Space installs per-user to `%LOCALAPPDATA%\Programs\RustSpace` and adds **Rust Space** shortcuts in the Start Menu and (by default) on the Desktop. User preferences and imported wallpapers are stored in `%LOCALAPPDATA%\RustSpace`.

### Option 2: Silent CLI Installation

```powershell
# Default silent install (includes Recommended startup, desktop-icon, and Desktop shortcut options)
msiexec.exe /i "RustSpace-x64.msi" /qn /norestart

# Silent install with optional defaults disabled
msiexec.exe /i "RustSpace-x64.msi" START_WITH_WINDOWS=0 HIDE_DESKTOP_ICONS=0 CREATE_DESKTOP_SHORTCUT=0 /qn /norestart
```

Available MSI properties:
- `START_WITH_WINDOWS=0` — disable launching on Windows sign-in.
- `HIDE_DESKTOP_ICONS=0` — keep Windows desktop icons visible by default.
- `CREATE_DESKTOP_SHORTCUT=0` — skip creating the Desktop shortcut icon.
- `LAUNCH_ON_EXIT=0` — skip launching Rust Space at the end of interactive setup.

### Verify Checksum (PowerShell)

```powershell
(Get-FileHash -Algorithm SHA256 .\RustSpace-x64.msi).Hash.ToLowerInvariant()
Get-Content .\RustSpace-x64.msi.sha256
```

### Background / Tray Mode

Launch directly into the system tray without opening the panel:

```powershell
"%LOCALAPPDATA%\Programs\RustSpace\rust-space.exe" --background
```

### Uninstall

Uninstall via **Windows Settings → Apps → Installed apps → Rust Space**, by re-running the MSI wizard (Repair / Uninstall), or silently from PowerShell/CMD:

```powershell
msiexec.exe /x "RustSpace-x64.msi" /qn /norestart
```

Uninstalling automatically removes the startup entry and ensures Windows desktop icons are restored.

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+Alt+Space` | Toggle Rust Space panel (global, customizable in Settings) |
| `Arrow Keys` | Navigate desktop tiles |
| `Enter` | Open selected item (or top search result) |
| `Ctrl+Shift+Enter` | Run selected item as Administrator |
| `Ctrl+F` | Focus search bar |
| `Ctrl+1` – `Ctrl+9` | Switch to category slot 1–9 |
| `Ctrl+,` | Open Settings |
| `Ctrl+Shift+N` | Create New Folder on Desktop |
| `F2` | Rename selected item |
| `Delete` | Move selected item(s) to Recycle Bin |
| `Shift+Delete` | Permanently delete selected item(s) (with confirmation) |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / Cut / Paste with Windows Explorer clipboard |
| `Shift+F10` | Open tile context menu for the selected item |
| `Shift+Right-Click` | Open native Windows Shell `IContextMenu` directly |
| `F5` | Refresh Desktop items |
| `Esc` | Close open menu/dialog, exit multi-select, clear search, or hide panel |

---

## Build from Source & Tests

### Prerequisites
- **Windows 10 / 11 (x64)**
- **Rust 1.95+** (`x86_64-pc-windows-msvc`)
- **Visual Studio Build Tools** with **Desktop development with C++**
- **.NET 6 Runtime** *(required only when packaging the `.msi` installer)*

### Build & Run

```powershell
git clone https://github.com/Aekkalak667/rust-space.git
cd rust-space

cargo build --release --locked
.\target\release\rust-space.exe
```

### Run Tests & Checks

```powershell
cargo fmt --all -- --check
cargo clippy --tests --locked -- -D warnings
cargo test --release --locked

# Live Windows Shell & wallpaper integration tests (interactive session)
cargo test --release --locked -- --ignored
```

### Build the MSI Installer

```powershell
.\installer\build.ps1
```

Outputs `target\installer\RustSpace-x64.msi` and `target\installer\RustSpace-x64.msi.sha256`.

---

## Architecture Overview

| Area | Files | Purpose |
| --- | --- | --- |
| **App Core** | `src/main.rs`, `src/panel_model.rs` | Slint UI bootstrap, event loop, callbacks, tray/hotkey orchestration, view models |
| **Desktop & Shell** | `src/desktop.rs`, `src/native.rs` | Desktop enumeration, thumbnails, file ops, Explorer clipboard, Drag & Drop, Live Sync, `IContextMenu`, safe icon hiding |
| **Catalog & Search** | `src/catalog.rs`, `src/hotkey.rs` | Custom & extension-based categories, ranked search, sorting, global hotkey parsing |
| **Appearance & State** | `src/theme.rs`, `src/wallpaper.rs`, `src/icon_treatment.rs`, `src/preferences.rs`, `src/updater.rs` | Graphite/Glass/Ivory palettes, wallpaper management, icon halo reduction, atomic JSON preferences, WinHTTP + CNG SHA-256 verified GitHub updater |
| **UI Layer** | `ui/panel.slint`, `ui/settings.slint`, `ui/categories.slint`, `ui/controls.slint`, `ui/artwork.slint` | Declarative bilingual Slint interface and bundled Anuphan font/wallpaper assets |
| **Packaging** | `build.rs`, `installer/RustSpace.wxs`, `installer/build.ps1` | Exe icon embedding, WiX v6 MSI setup wizard, checksum & optional Authenticode signing |

---

## Community & Documentation

- **Contributing**: See [CONTRIBUTING.md](CONTRIBUTING.md) for dev setup, coding standards, and pull request guidelines.
- **Security**: See [SECURITY.md](SECURITY.md) for supported versions, private vulnerability reporting, and security design guarantees.
- **Changelog**: See [CHANGELOG.md](CHANGELOG.md) for full release history.
- **Design & Performance Notes**: [Design Spec](docs/superpowers/specs/2026-12-10-rust-space-windows-design.md) · [Performance Baseline](docs/performance.md)

---

## License

- **Rust Space** is licensed under the [MIT License](LICENSE).
- **Slint** UI toolkit is used under the [Slint Royalty-free License 2.0](https://slint.dev/docs/slint/src/overview/licensing.html) (license file bundled with installer).
- **Anuphan** font is licensed under the [SIL Open Font License 1.1](ui/fonts/OFL-Anuphan.txt).
