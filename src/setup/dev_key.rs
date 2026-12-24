//! Developer key verification (SHA-256 via Windows CNG) and `dev_mode` config writer
//! for unlocking the Design Lab inside installed builds.

use std::path::Path;

use windows::Win32::Security::Cryptography::{BCRYPT_ALG_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

/// SHA-256 hex digest of the default dev unlock key (`aurari-dev-2026`).
/// Override at build time with `AURARI_DEV_KEY_HASH=<64-char-hex>`.
const DEFAULT_DEV_KEY_HASH: &str = "471185571724b9dcf546ad9a5101bb0995875e2848814772ea6d4990940ffd76";

fn expected_hash_hex() -> &'static str {
    option_env!("AURARI_DEV_KEY_HASH")
        .map(str::trim)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or(DEFAULT_DEV_KEY_HASH)
}

/// Computes lowercase hex SHA-256 of `data` using Windows CNG (zero extra crates).
pub fn sha256_hex(data: &[u8]) -> Option<String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_ALG_HANDLE(BCRYPT_SHA256_ALG_HANDLE.0), None, data, &mut out) }
        .is_ok()
        .then(|| {
            let mut s = String::with_capacity(64);
            for b in out {
                use std::fmt::Write;
                let _ = write!(s, "{b:02x}");
            }
            s
        })
}

/// Returns `true` when `input` (trimmed) matches the configured SHA-256 dev key hash.
pub fn verify_dev_key(input: &str) -> bool {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(got) = sha256_hex(trimmed.as_bytes()) else {
        return false;
    };
    got.eq_ignore_ascii_case(expected_hash_hex())
}

/// Writes `dev_mode = true` under `[general]` in `<install_dir>\data\config.toml`,
/// preserving existing settings in the file if present.
pub fn enable_dev_mode_in_dir(install_dir: &Path) -> std::io::Result<()> {
    let data_dir = install_dir.join("data");
    std::fs::create_dir_all(&data_dir)?;
    let path = data_dir.join("config.toml");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let updated = set_general_dev_mode(&existing, true);
    std::fs::write(path, updated)
}

fn set_general_dev_mode(toml_text: &str, enabled: bool) -> String {
    let val = if enabled { "true" } else { "false" };
    let mut out = Vec::new();
    let mut in_general = false;
    let mut saw_general = false;
    let mut replaced = false;

    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_general && !replaced {
                let mut trailing_blanks = 0;
                while out.last().is_some_and(|l: &String| l.is_empty()) {
                    out.pop();
                    trailing_blanks += 1;
                }
                out.push(format!("dev_mode = {val}"));
                for _ in 0..trailing_blanks {
                    out.push(String::new());
                }
                replaced = true;
            }
            in_general = trimmed == "[general]";
            if in_general {
                saw_general = true;
            }
            out.push(line.to_string());
            continue;
        }
        if in_general && trimmed.starts_with("dev_mode") && trimmed.contains('=') {
            out.push(format!("dev_mode = {val}"));
            replaced = true;
            continue;
        }
        out.push(line.to_string());
    }

    if in_general && !replaced {
        out.push(format!("dev_mode = {val}"));
    } else if !saw_general {
        if !out.is_empty() && !out.last().is_some_and(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push("[general]".to_string());
        out.push(format!("dev_mode = {val}"));
    }

    let mut s = out.join("\n");
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_default_dev_key() {
        assert!(verify_dev_key("aurari-dev-2026"));
        assert!(verify_dev_key("  aurari-dev-2026 \n"));
        assert!(!verify_dev_key(""));
        assert!(!verify_dev_key("wrong-key"));
    }

    #[test]
    fn sets_dev_mode_cleanly_in_toml() {
        let empty = set_general_dev_mode("", true);
        assert_eq!(empty, "[general]\ndev_mode = true\n");

        let existing = "[general]\nlanguage = \"pt-BR\"\n\n[taskbar]\nenabled = true\n";
        let updated = set_general_dev_mode(existing, true);
        assert!(updated.contains("[general]\nlanguage = \"pt-BR\"\ndev_mode = true\n"));
        assert!(updated.contains("[taskbar]\nenabled = true"));

        let replaced = set_general_dev_mode("[general]\ndev_mode = false\n", true);
        assert_eq!(replaced, "[general]\ndev_mode = true\n");
    }
}
