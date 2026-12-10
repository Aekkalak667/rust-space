# Security Policy

## Supported Versions

Security fixes are provided for the latest minor release line:

| Version | Supported |
| --- | --- |
| `0.2.x` | :white_check_mark: Yes |
| `< 0.2.0` | :x: No |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately through **GitHub Security Advisories**:

- Go to the [Security Advisories page](https://github.com/Aekkalak667/rust-space/security/advisories/new) and click **Report a vulnerability**.

When reporting, please include:
- A clear description of the issue and potential impact.
- Affected Rust Space version and Windows build (`winver`).
- Minimal reproduction steps or proof-of-concept.

We will acknowledge reports within 5 business days and coordinate disclosure once a fix is verified and released.

## Security Design Guarantees

Rust Space interacts closely with the Windows Desktop Shell and local filesystem, so it is built with the following defensive guarantees:

- **Per-User, Least-Privilege Installation**: Installs to `%LOCALAPPDATA%\Programs\RustSpace` without requiring Administrator elevation.
- **No Telemetry or Network Phone-Home**: The runtime application makes no outbound network requests and collects no analytics.
- **Safe Shell & File Operations**:
  - Validated filename and path handling when creating, renaming, copying, or deleting items.
  - Permanent deletion (`Shift+Delete`) requires explicit confirmation; default `Delete` routes through the Windows Recycle Bin.
  - Registry and uninstall actions use absolute `%SystemRoot%\System32\reg.exe` (`System64Folder`) paths and touch only Rust Space's own keys/values.
- **Reversible Desktop Icon Hiding**: Hiding Windows desktop icons tracks app ownership via a dedicated marker and automatically restores icons on normal exit, crash recovery on next start, or uninstall.
- **Bounded & Atomic Local Storage**: Preference files (`%LOCALAPPDATA%\RustSpace`) enforce strict size limits on read and use atomic temporary-file replacement on save; imported wallpapers are validated and constrained to supported raster formats (JPEG, PNG, WebP).
- **Verified Installer Supply Chain**: Release builds pin exact dependency versions (`--locked`), verify WiX toolset SHA-256 checksums before extraction, and publish `.msi.sha256` checksum files alongside every release.
