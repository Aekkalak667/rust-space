# Changelog

All notable changes to **Rust Space** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **Ghost Host Architecture & Ultra-Low-Resource Mode**:
  - Single-binary dual-mode architecture: pure Win32 `--background` Ghost Host (~0.44 MB working set / ~2.0 MB private RAM, 0 MB GPU, 0% idle CPU) manages system tray, global hotkey, desktop-icon hiding, and `WM_SETTINGCHANGE` wallpaper notifications, spawning `--panel` on demand over Win32 IPC.
  - Auto-hibernating `--panel` trims working set and clears wallpaper/rendered tiles on hide, exiting cleanly after 90 seconds of inactivity (respecting active dialogs, drag/menu/file-op/update blockers) while the Ghost Host remains instantly responsive.
- **Daily GitHub Update Notification & One-Click SHA-256 Verified MSI Updater**:
  - Native Windows WinHTTP (TLS 1.2+) update checker with manual per-hop redirect validation against trusted GitHub hosts and zero new Rust crate dependencies.
  - Checks GitHub Releases at most once every 24 hours when the panel is opened (zero network activity while hidden in tray), with an in-panel update banner (**Update now**, **Notes**, dismiss) and **Settings → General → Updates** controls (daily auto-check toggle, manual **Check now**, **Update to v...**, and **Release notes**).
  - Streaming Windows CNG SHA-256 verification against the release `.sha256` sidecar into an atomic temporary file before restoring Windows desktop icons, launching `msiexec.exe /i`, and exiting cleanly.

### Changed
- Switched Slint to `renderer-software` only (removing `renderer-femtovg` and `opengl32.dll` dependency), dropped unused `image` `bmp` decoder, enabled `opt-level = "s"` + full LTO, loaded the tray icon directly from PE resource #1, removed 6-second wallpaper polling in favor of `WM_SETTINGCHANGE(SPI_SETDESKWALLPAPER)`, and polished Slint clipping/shadow/scroll-thumb animations—shrinking `rust-space.exe` from 17.24 MiB to 12.79 MiB and `RustSpace-x64.msi` from 7.65 MiB to 6.42 MiB.

## [0.2.0] - 2026-12-10

### Added
- **Primary Desktop Replacement Mode**:
  - Single-click selection (`Ctrl+Click` multi-select) and double-click to open (configurable to single-click open in Settings).
  - Direct file operations from the panel: inline rename (`F2`), Move to Recycle Bin (`Delete`), permanent delete with confirmation (`Shift+Delete`), New Folder (`Ctrl+Shift+N`), and New File.
  - Native Windows Explorer clipboard synchronization (`Ctrl+C`, `Ctrl+X`, `Ctrl+V`).
  - Bidirectional Drag & Drop: drag items out of Rust Space into Windows Explorer or other apps, and drop external files onto the panel to copy them to the Desktop (automatically added to the active custom category).
  - Live Desktop Sync that refreshes the grid automatically when Desktop files change.
  - Empty-space context menu (New Folder, New File, Paste, Refresh, Open Desktop Folder).
- **Native Windows `IContextMenu` Integration**:
  - Hybrid right-click menu with fast built-in actions plus full Windows Shell context menu via **More Windows options** or `Shift+Right-Click`.
- **Safe Hide Windows Desktop Icons**:
  - Optional mode to hide native Windows desktop icons while Rust Space is running, with automatic restoration on app exit, crash recovery, or uninstall, plus an instant toggle from the system tray menu.
- **Picture Thumbnail Cards**:
  - Native cropped thumbnail previews on tiles for image files directly in the grid.
- **Embedded Application Icon & Interactive English MSI Setup Wizard**:
  - Embedded Rust Space icon resource inside `rust-space.exe` (taskbar, Alt+Tab, Start Menu, and Add/Remove Programs).
  - Interactive English MSI installer wizard with recommended options pre-selected: **Start Rust Space with Windows (Recommended)** and **Hide Windows desktop icons while Rust Space is running (Recommended)**, plus silent CLI flags (`START_WITH_WINDOWS=0`, `HIDE_DESKTOP_ICONS=0`, `LAUNCH_ON_EXIT=0`).

### Changed
- Improved installer uninstall cleanup to remove autorun and hidden-icon markers cleanly while preserving settings across upgrades.

## [0.1.6] - 2026-12-10

### Added
- Power-user keyboard shortcuts (`Ctrl+F`, `Ctrl+,`, `Ctrl+1`–`9`, `F5`, `Ctrl+Shift+Enter` Run as Administrator, `Shift+F10` tile menu).
- Ranked search across filenames and extensions, plus sort order controls.
- Auto-hide on blur toggle and Start with Windows option in Settings.
- Security hardening for preference loading, wallpaper import validation, and atomic file persistence.

### Changed
- Performance optimizations for icon caching, UI responsiveness, and pro UI/UX polish across Graphite, Glass, and Ivory themes.

## [0.1.5] - 2026-12-10

### Added
- Category editing and deletion from the sidebar context menu.
- Multi-extension category rules and improved custom category management.

### Fixed
- Real Desktop folder identification and dedicated archive icon rendering.
- Theme card click hit-testing and category creation dialog polish.
- Overlapping wallpaper action buttons and Windows Shell icon white-halo reduction.
- MSI build support while the explicit-target application executable is open.

## [0.1.0] - 2026-12-10

### Added
- Initial Windows release of **Rust Space** built with Rust, Slint, and Win32 Shell APIs.
- Centered desktop panel toggled via global hotkey (`Ctrl+Alt+Space`) or system tray icon (`--background` tray mode).
- Graphite, Glass, and Ivory themes, built-in and imported custom wallpapers, Thai/English UI, and Anuphan typography.
- Per-user Windows Installer (`.msi`) packaged with WiX v6 and SHA-256 verification.

[0.2.0]: https://github.com/Aekkalak667/rust-space/releases/tag/v0.2.0
[0.1.6]: https://github.com/Aekkalak667/rust-space/commit/4418dec
[0.1.5]: https://github.com/Aekkalak667/rust-space/commit/b3beda1
[0.1.0]: https://github.com/Aekkalak667/rust-space/commit/c375e54
