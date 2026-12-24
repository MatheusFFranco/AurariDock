// Embeds res/app.rc (Windows manifest: per-monitor DPI v2, long paths; the
// app icon).
fn main() {
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=res/aurari-dock.ico");
    // Its DLLs come from System32 only: the setup runs in the downloads
    // folder, where anyone's DLL may lie, and asks for an administrator.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let rc = if std::env::var_os("CARGO_FEATURE_STORE").is_some() { store_resources() } else { "res/app.rc".into() };
    embed_resource::compile(rc, embed_resource::NONE)
        .manifest_required()
        .expect("failed to compile res/app.rc");
    pack_i18n();
}

const I18N_LANGS: &[&str] = &["pt-BR", "zh-CN", "es", "fr", "de", "hi", "ja", "ko", "ru", "vi", "tr", "he"];

fn compress_lz(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + src.len() / 2);
    out.extend_from_slice(&(src.len() as u32).to_le_bytes());
    let mut head = [usize::MAX; 4096];
    let mut i = 0usize;
    let mut lit_start = 0usize;

    let flush_lits = |out: &mut Vec<u8>, src: &[u8], start: usize, end: usize| {
        let mut p = start;
        while p < end {
            let chunk = (end - p).min(128);
            out.push((chunk - 1) as u8);
            out.extend_from_slice(&src[p..p + chunk]);
            p += chunk;
        }
    };

    while i + 3 <= src.len() {
        let key = ((src[i] as u32) << 16) | ((src[i + 1] as u32) << 8) | (src[i + 2] as u32);
        let h = (key.wrapping_mul(2_654_435_761) >> 20) as usize;
        let prev = head[h];
        head[h] = i;

        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        if prev != usize::MAX {
            let dist = i - prev;
            if (1..=65535).contains(&dist) && src[prev] == src[i] && src[prev + 1] == src[i + 1] && src[prev + 2] == src[i + 2] {
                let max_len = (src.len() - i).min(130);
                let mut len = 3usize;
                while len < max_len && src[prev + len] == src[i + len] {
                    len += 1;
                }
                best_len = len;
                best_dist = dist;
            }
        }

        if best_len >= 4 {
            flush_lits(&mut out, src, lit_start, i);
            out.push(0x80 | ((best_len - 3) as u8));
            out.extend_from_slice(&(best_dist as u16).to_le_bytes());
            i += best_len;
            lit_start = i;
        } else {
            i += 1;
        }
    }
    flush_lits(&mut out, src, lit_start, src.len());
    out
}

fn parse_lang_map(text: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    for line in text.strip_prefix('\u{FEFF}').unwrap_or(text).lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('\t')
            && !k.is_empty()
            && !v.trim().is_empty()
            && !v.contains('\t')
        {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

fn pack_i18n() {
    let lang_dir = std::path::Path::new("src/i18n/lang");
    let keys_path = lang_dir.join("keys.txt");
    println!("cargo:rerun-if-changed={}", keys_path.display());

    let mut all_keys = std::collections::BTreeSet::new();
    let keys_raw = std::fs::read_to_string(&keys_path).expect("read src/i18n/lang/keys.txt");
    for line in keys_raw.strip_prefix('\u{FEFF}').unwrap_or(&keys_raw).lines() {
        let k = line.trim_end_matches('\r');
        if !k.is_empty() && !k.starts_with('#') {
            all_keys.insert(k.to_string());
        }
    }

    let mut lang_maps = Vec::with_capacity(I18N_LANGS.len());
    for &code in I18N_LANGS {
        let p = lang_dir.join(format!("{code}.txt"));
        println!("cargo:rerun-if-changed={}", p.display());
        let raw = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
        let map = parse_lang_map(&raw);
        for k in map.keys() {
            all_keys.insert(k.clone());
        }
        lang_maps.push((code, map));
    }

    let ordered_keys: Vec<String> = all_keys.into_iter().collect();
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let pack_dir = out_dir.join("i18n");
    std::fs::create_dir_all(&pack_dir).expect("create OUT_DIR/i18n");

    let keys_blob = ordered_keys.join("\n");
    std::fs::write(pack_dir.join("keys.bin"), compress_lz(keys_blob.as_bytes())).expect("write keys.bin");

    let mut rs = String::new();
    rs.push_str("pub const KEYS_PACKED: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/i18n/keys.bin\"));\n");
    rs.push_str("pub fn lang_packed(code: &str) -> &'static [u8] {\n    match code {\n");
    for (code, map) in &lang_maps {
        let vals: Vec<&str> = ordered_keys.iter().map(|k| map.get(k).map_or("", String::as_str)).collect();
        let blob = vals.join("\n");
        let bin_name = format!("{code}.bin");
        std::fs::write(pack_dir.join(&bin_name), compress_lz(blob.as_bytes())).expect("write lang bin");
        rs.push_str(&format!(
            "        \"{code}\" => include_bytes!(concat!(env!(\"OUT_DIR\"), \"/i18n/{bin_name}\")),\n"
        ));
    }
    rs.push_str("        _ => &[],\n    }\n}\n");
    std::fs::write(out_dir.join("i18n_pack.rs"), rs).expect("write i18n_pack.rs");
}

/// The Store's package gives the app its identity, so its manifest names no
/// other package.
fn store_resources() -> std::path::PathBuf {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let here = std::env::current_dir().expect("the project's folder");
    let manifest = std::fs::read_to_string("res/app.manifest").expect("app.manifest");
    let kept: Vec<&str> = manifest.lines().filter(|l| !l.trim_start().starts_with("<msix ")).collect();
    assert_eq!(kept.len() + 1, manifest.lines().count(), "one <msix> line");
    std::fs::write(out.join("store.manifest"), kept.join("\n")).expect("store.manifest");
    let path = |p: std::path::PathBuf| p.display().to_string().replace('\\', "/");
    let rc = format!("1 24 \"{}\"\n1 ICON \"{}\"\n", path(out.join("store.manifest")), path(here.join("res/aurari-dock.ico")));
    std::fs::write(out.join("store.rc"), rc).expect("store.rc");
    out.join("store.rc")
}
