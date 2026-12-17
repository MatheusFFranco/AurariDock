# Contributing to Aurari Dock

Thanks for helping improve Aurari Dock! Bug reports, feature ideas, translations, and pull requests are welcome.

## Before You Start

- **Found a bug?** [Open an issue](https://github.com/MatheusFFranco/AurariDock/issues/new/choose) with steps to reproduce and your Windows 11 / Aurari Dock version.
- **Want to propose a feature?** Open an issue first so we can discuss keeping the app fast, native, and lightweight.
- **Found a security vulnerability?** Report it privately following [SECURITY.md](SECURITY.md).

## Building & Testing

You need Windows 11, [Rust](https://rustup.rs) (MSVC toolchain), and Visual Studio C++ Build Tools.

```powershell
git clone https://github.com/MatheusFFranco/AurariDock.git
cd AurariDock
cargo test
cargo build --release
powershell -ExecutionPolicy Bypass -File scripts\package-aurari.ps1
```

## Guidelines

- Keep pull requests focused (one fix or feature per PR).
- Ensure `cargo test` passes with zero warnings and add unit tests for new logic.
- Update `src/i18n/lang/*.txt` and `keys.txt` (`$env:NP_WRITE_KEYS = "1"; cargo test keys_txt`) when adding UI strings.
- Never commit personal data, OAuth client secrets, or signing keys.
