## Summary

<!-- Briefly describe what this pull request changes and why. -->

Fixes #

## Type of Change

- [ ] Bug fix (non-breaking change that fixes an issue)
- [ ] New feature (non-breaking change that adds functionality)
- [ ] Performance or UI/UX improvement
- [ ] Documentation / packaging / CI update
- [ ] Breaking change

## Verification Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --tests --locked -- -D warnings` passes
- [ ] `cargo test --release --locked` passes
- [ ] Live Windows session tests (`cargo test --release --locked -- --ignored`) checked (if touching Desktop Shell / Win32 / Wallpaper)
- [ ] Bilingual UI text (**Thai + English**) updated (if touching user-facing strings)
- [ ] `Cargo.lock` untouched (unless dependency changes are intentional)

## Manual Testing Notes

<!-- Describe how you tested this on Windows (e.g., Windows version, DPI scale, interactive checks, screenshots). -->
