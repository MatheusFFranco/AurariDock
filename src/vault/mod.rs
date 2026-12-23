//! Obsidian-compatible local Vault engine (`.md` notes, `.canvas` boards,
//! images, PDFs, `[[wikilinks]]`, `#tags`, backlinks, and Local/Global graphs).
//!
//! Works out-of-the-box with Aurari Dock's built-in `data\vault\` folder OR
//! directly on any existing Obsidian vault folder on disk.

pub mod canvas;
pub mod graph;
pub mod groups;
pub mod markdown;
pub mod render_canvas;
pub mod render_md;
pub mod studio;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::Local;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::core::HSTRING;

use crate::config::data_dir;
use crate::i18n::tr;
use crate::kept;
use graph::{ForceGraph, GraphEdge, GraphNode};
use markdown::{LinkRef, parse_markdown};

const MAX_SCAN_FILES: usize = 5000;
const MAX_MD_BYTES: u64 = 2 * 1024 * 1024;

/// Persisted vault selection (`data\vault_config.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultConfig {
    /// Custom Obsidian or user folder; `None` uses the built-in `data\vault\` folder.
    pub custom_root: Option<PathBuf>,
    /// Recently opened vaults for 1-click switching.
    pub recent: Vec<PathBuf>,
}

impl VaultConfig {
    pub fn load() -> Self {
        kept::load(&data_dir().join("vault_config.json"))
    }

    pub fn save(&self) {
        let _ = kept::save(&data_dir().join("vault_config.json"), self);
    }

    /// Active vault directory on disk (falls back to `data\vault\`).
    pub fn active_root(&self) -> PathBuf {
        self.custom_root
            .as_ref()
            .filter(|p| p.is_dir())
            .cloned()
            .unwrap_or_else(default_vault_dir)
    }

    /// Selects a custom Obsidian/user folder and remembers it in `recent`.
    pub fn set_root(&mut self, dir: PathBuf) {
        self.recent.retain(|p| p != &dir);
        self.recent.insert(0, dir.clone());
        self.recent.truncate(8);
        self.custom_root = Some(dir);
        self.save();
    }
}

/// Default built-in vault folder (`data\vault`).
pub fn default_vault_dir() -> PathBuf {
    data_dir().join("vault")
}

/// Ensures the built-in vault exists with a friendly starter note on first open.
pub fn ensure_default_vault(root: &Path) {
    if std::fs::create_dir_all(root).is_err() {
        return;
    }
    let has_any = std::fs::read_dir(root)
        .ok()
        .is_some_and(|mut it| it.any(|e| e.ok().is_some_and(|de| !de.file_name().to_string_lossy().starts_with('.'))));
    if !has_any {
        let welcome = format!(
            "# {}\n\n{}\n\n- {}\n- {}\n",
            crate::i18n::tr("Welcome to Aurari Studio"),
            crate::i18n::tr("Your notes are plain Markdown and Canvas files stored right on your PC — fully compatible with Obsidian."),
            crate::i18n::tr("Link notes with [[Inbox]] or organize ideas with #aurari #design"),
            crate::i18n::tr("You can switch to an existing Obsidian folder anytime."),
        );
        let _ = std::fs::write(root.join("Welcome.md"), welcome);
    }
}

/// Supported file types inside a vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    Markdown,
    Canvas,
    Image,
    Pdf,
    Other,
}

impl FileKind {
    pub fn from_path(p: &Path) -> Self {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "md" | "markdown" => Self::Markdown,
            "canvas" => Self::Canvas,
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" => Self::Image,
            "pdf" => Self::Pdf,
            _ => Self::Other,
        }
    }
}

/// One indexed file inside a vault.
#[derive(Clone, Debug)]
pub struct VaultEntry {
    /// Vault-relative path using `/` separators (e.g. `"design/Typography.md"`).
    pub rel_path: String,
    /// Filename stem without extension (e.g. `"Typography"`).
    pub stem: String,
    /// Display title (frontmatter `title` -> first `# H1` -> filename stem).
    pub title: String,
    pub kind: FileKind,
    pub modified_ms: i64,
    pub size_bytes: u64,
    pub tags: Vec<String>,
    pub out_links: Vec<LinkRef>,
    pub embeds: Vec<String>,
    pub excerpt: String,
}

/// In-memory index of a Vault directory (notes, canvases, attachments, and link graph).
#[derive(Clone, Debug, Default)]
pub struct VaultIndex {
    pub root: PathBuf,
    pub entries: Vec<VaultEntry>,
    by_rel_lower: HashMap<String, usize>,
    by_stem_lower: HashMap<String, Vec<usize>>,
    backlinks_map: HashMap<usize, Vec<usize>>,
}

impl VaultIndex {
    /// Recursively scans `root`, parsing `.md` links/tags/excerpts and building the backlink graph.
    pub fn scan(root: &Path) -> Self {
        let mut entries = Vec::new();
        scan_dir(root, root, &mut entries);
        entries.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| a.rel_path.cmp(&b.rel_path)));

        let mut by_rel_lower = HashMap::with_capacity(entries.len());
        let mut by_stem_lower: HashMap<String, Vec<usize>> = HashMap::with_capacity(entries.len());
        for (idx, e) in entries.iter().enumerate() {
            by_rel_lower.insert(e.rel_path.to_ascii_lowercase(), idx);
            by_stem_lower.entry(e.stem.to_ascii_lowercase()).or_default().push(idx);
            if let Some(fname) = e.rel_path.rsplit('/').next().map(str::to_ascii_lowercase)
                && fname != e.stem.to_ascii_lowercase()
            {
                let bucket = by_stem_lower.entry(fname).or_default();
                if !bucket.contains(&idx) {
                    bucket.push(idx);
                }
            }
        }

        let mut index = Self {
            root: root.to_path_buf(),
            entries,
            by_rel_lower,
            by_stem_lower,
            backlinks_map: HashMap::new(),
        };
        index.rebuild_backlinks();
        index
    }

    fn rebuild_backlinks(&mut self) {
        self.backlinks_map.clear();
        for src in 0..self.entries.len() {
            let targets: Vec<String> = self.entries[src].out_links.iter().map(|l| l.target.clone()).collect();
            for target in targets {
                if let Some(dst) = self.resolve_index(&target)
                    && dst != src
                {
                    let list = self.backlinks_map.entry(dst).or_default();
                    if !list.contains(&src) {
                        list.push(src);
                    }
                }
            }
        }
    }

    /// Resolves an Obsidian `[[target]]` or relative path to an entry index.
    pub fn resolve_index(&self, raw_target: &str) -> Option<usize> {
        let clean = raw_target.split('#').next().unwrap_or("").trim().replace('\\', "/");
        let clean = clean.trim_start_matches("./").trim_start_matches('/');
        if clean.is_empty() {
            return None;
        }
        let lower = clean.to_ascii_lowercase();
        if let Some(&idx) = self.by_rel_lower.get(&lower) {
            return Some(idx);
        }
        if !lower.ends_with(".md")
            && let Some(&idx) = self.by_rel_lower.get(&format!("{lower}.md"))
        {
            return Some(idx);
        }
        let stem_key = lower.strip_suffix(".md").unwrap_or(&lower);
        let tail = stem_key.rsplit('/').next().unwrap_or(stem_key);
        if let Some(cands) = self.by_stem_lower.get(tail) {
            // Prefer exact suffix match if target included a subfolder, else shortest path (Obsidian rule).
            if stem_key.contains('/')
                && let Some(&m) = cands.iter().find(|&&i| {
                    let p = self.entries[i].rel_path.to_ascii_lowercase();
                    p.ends_with(&format!("{stem_key}.md")) || p.ends_with(&lower)
                })
            {
                return Some(m);
            }
            return cands.iter().copied().min_by_key(|&i| self.entries[i].rel_path.len());
        }
        None
    }

    pub fn resolve_wikilink(&self, target: &str) -> Option<&VaultEntry> {
        self.resolve_index(target).map(|i| &self.entries[i])
    }

    /// Returns all entries that link to `rel_path`.
    pub fn backlinks(&self, rel_path: &str) -> Vec<&VaultEntry> {
        let Some(&dst) = self.by_rel_lower.get(&rel_path.to_ascii_lowercase()) else { return Vec::new() };
        self.backlinks_map
            .get(&dst)
            .map(|ids| ids.iter().map(|&i| &self.entries[i]).collect())
            .unwrap_or_default()
    }

    /// Searches notes & canvases by title, relative path, tag, or excerpt.
    pub fn search(&self, query: &str) -> Vec<&VaultEntry> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.entries.iter().filter(|e| matches!(e.kind, FileKind::Markdown | FileKind::Canvas)).collect();
        }
        self.entries
            .iter()
            .filter(|e| {
                e.title.to_ascii_lowercase().contains(&q)
                    || e.rel_path.to_ascii_lowercase().contains(&q)
                    || e.tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
                    || e.excerpt.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    /// Collects all unique tags across the vault (sorted alphabetically).
    pub fn all_tags(&self) -> Vec<String> {
        let mut set: Vec<String> = Vec::new();
        for e in &self.entries {
            for t in &e.tags {
                if !set.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                    set.push(t.clone());
                }
            }
        }
        set.sort_by_key(|s| s.to_ascii_lowercase());
        set
    }

    /// Builds a Local Graph centered on `center_rel` up to `depth` hops.
    pub fn graph_local(&self, center_rel: &str, depth: usize) -> ForceGraph {
        let Some(&center) = self.by_rel_lower.get(&center_rel.to_ascii_lowercase()) else {
            return ForceGraph::default();
        };
        let mut visited: HashSet<usize> = HashSet::from([center]);
        let mut queue: VecDeque<(usize, usize)> = VecDeque::from([(center, 0)]);
        while let Some((cur, d)) = queue.pop_front() {
            if d >= depth {
                continue;
            }
            for link in &self.entries[cur].out_links {
                if let Some(nxt) = self.resolve_index(&link.target)
                    && visited.insert(nxt)
                {
                    queue.push_back((nxt, d + 1));
                }
            }
            if let Some(backs) = self.backlinks_map.get(&cur) {
                for &b in backs {
                    if visited.insert(b) {
                        queue.push_back((b, d + 1));
                    }
                }
            }
        }
        let mut ids: Vec<usize> = visited.into_iter().collect();
        ids.sort_unstable();
        self.build_graph(&ids)
    }

    /// Builds a Global Graph optionally filtered by `#tag` and/or folder prefix.
    pub fn graph_global(&self, tag_filter: Option<&str>, folder_filter: Option<&str>) -> ForceGraph {
        let tag_l = tag_filter.map(|t| t.trim_start_matches('#').to_ascii_lowercase()).filter(|s| !s.is_empty());
        let folder_l = folder_filter.map(|f| f.trim().trim_matches('/').to_ascii_lowercase()).filter(|s| !s.is_empty());
        let ids: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e.kind, FileKind::Markdown | FileKind::Canvas))
            .filter(|(_, e)| {
                tag_l.as_ref().is_none_or(|t| e.tags.iter().any(|et| et.to_ascii_lowercase().starts_with(t)))
                    && folder_l.as_ref().is_none_or(|f| e.rel_path.to_ascii_lowercase().starts_with(f))
            })
            .map(|(i, _)| i)
            .collect();
        self.build_graph(&ids)
    }

    fn build_graph(&self, entry_ids: &[usize]) -> ForceGraph {
        let mut local_map: HashMap<usize, usize> = HashMap::with_capacity(entry_ids.len());
        let mut nodes: Vec<GraphNode> = Vec::with_capacity(entry_ids.len());
        for (pos, &eid) in entry_ids.iter().enumerate() {
            local_map.insert(eid, pos);
            let e = &self.entries[eid];
            nodes.push(GraphNode {
                id: e.rel_path.clone(),
                label: e.title.clone(),
                kind: e.kind,
                x: 0.0,
                y: 0.0,
                vx: 0.0,
                vy: 0.0,
                degree: 0,
                pinned: false,
            });
        }
        let mut edges = Vec::new();
        for &src_eid in entry_ids {
            let from = local_map[&src_eid];
            for link in &self.entries[src_eid].out_links {
                if let Some(dst_eid) = self.resolve_index(&link.target)
                    && let Some(&to) = local_map.get(&dst_eid)
                    && from != to
                    && !edges.contains(&GraphEdge { from, to })
                {
                    edges.push(GraphEdge { from, to });
                    nodes[from].degree += 1;
                    nodes[to].degree += 1;
                }
            }
        }
        ForceGraph::new(nodes, edges)
    }

    pub fn full_path(&self, rel_path: &str) -> Option<PathBuf> {
        safe_join(&self.root, rel_path)
    }
}

fn scan_dir(root: &Path, cur: &Path, out: &mut Vec<VaultEntry>) {
    if out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(cur) else { return };
    for entry in rd.flatten() {
        if out.len() >= MAX_SCAN_FILES {
            return;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') || name_str.eq_ignore_ascii_case("node_modules") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            scan_dir(root, &path, out);
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let kind = FileKind::from_path(&path);
        if kind == FileKind::Other {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else { continue };
        let rel_path = rel.to_string_lossy().replace('\\', "/");
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);

        let (title, tags, out_links, embeds, excerpt) = if kind == FileKind::Markdown && meta.len() <= MAX_MD_BYTES {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let parsed = parse_markdown(&text);
                    (parsed.title.unwrap_or_else(|| stem.clone()), parsed.tags, parsed.links, parsed.embeds, parsed.excerpt)
                }
                Err(_) => (stem.clone(), Vec::new(), Vec::new(), Vec::new(), String::new()),
            }
        } else {
            (stem.clone(), Vec::new(), Vec::new(), Vec::new(), String::new())
        };

        out.push(VaultEntry {
            rel_path,
            stem,
            title,
            kind,
            modified_ms,
            size_bytes: meta.len(),
            tags,
            out_links,
            embeds,
            excerpt,
        });
    }
}

/// Joins a vault-relative path safely (rejecting `..` or absolute/root prefixes).
pub fn safe_join(root: &Path, rel: &str) -> Option<PathBuf> {
    let norm = rel.trim().replace('\\', "/");
    if norm.is_empty() {
        return None;
    }
    let mut out = root.to_path_buf();
    for comp in Path::new(&norm).components() {
        match comp {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// Creates or overwrites a `.md` note inside `root` safely.
pub fn write_note(root: &Path, rel_path: &str, content: &str) -> Result<PathBuf, String> {
    let rel = if rel_path.to_ascii_lowercase().ends_with(".md") {
        rel_path.to_string()
    } else {
        format!("{rel_path}.md")
    };
    let path = safe_join(root, &rel).ok_or_else(|| "Invalid vault path".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, content).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Creates or returns today's Daily Note (`Diário/YYYY-MM-DD.md`) with a light template.
pub fn ensure_daily_note(root: &Path) -> Result<(PathBuf, String), String> {
    let date = Local::now().format("%Y-%m-%d").to_string();
    let dir = root.join("Diário");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{date}.md"));
    let rel = format!("Diário/{date}.md");
    if !path.exists() {
        let template = format!(
            "# {date}\n\n## Tarefas\n- [ ] \n\n## Notas\n\n## Capturas\n"
        );
        std::fs::write(&path, template).map_err(|e| e.to_string())?;
    }
    Ok((path, rel))
}

/// Appends a timestamped quick-capture bullet under `## Capturas` in today's Daily Note.
pub fn append_quick_capture(root: &Path, text: &str) -> Result<PathBuf, String> {
    let body = text.trim();
    if body.is_empty() {
        return Err("Nothing to capture".into());
    }
    let (daily, _) = ensure_daily_note(root)?;
    let time = Local::now().format("%H:%M").to_string();
    let bullet = format!("- **{time}** — {body}\n");
    let mut existing = std::fs::read_to_string(&daily).unwrap_or_default();
    if let Some(pos) = existing.find("## Capturas") {
        let after = pos + "## Capturas".len();
        let insert_at = existing[after..].find('\n').map_or(existing.len(), |n| after + n + 1);
        let prefix_nl = if insert_at > 0 && !existing[..insert_at].ends_with('\n') { "\n" } else { "" };
        existing.insert_str(insert_at, &format!("{prefix_nl}{bullet}"));
    } else {
        if !existing.is_empty() && !existing.ends_with('\n') {
            existing.push('\n');
        }
        existing.push_str(&format!("\n## Capturas\n{bullet}"));
    }
    std::fs::write(&daily, existing).map_err(|e| e.to_string())?;
    Ok(daily)
}

/// Creates or returns a Meeting Note (`Reuniões/YYYY-MM-DD - <Title>.md`).
pub fn ensure_meeting_note(
    root: &Path,
    title: &str,
    when: &str,
    meeting_url: Option<&str>,
) -> Result<(PathBuf, String), String> {
    let date = Local::now().format("%Y-%m-%d").to_string();
    let clean_title: String = title
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let trimmed = clean_title.trim().chars().take(60).collect::<String>();
    let safe_title = if trimmed.is_empty() { "Reunião".to_string() } else { trimmed };
    let dir = root.join("Reuniões");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file_name = format!("{date} - {safe_title}.md");
    let path = dir.join(&file_name);
    let rel = format!("Reuniões/{file_name}");
    if !path.exists() {
        let display_title = if title.trim().is_empty() { "Reunião" } else { title.trim() };
        let link_line = match meeting_url.map(str::trim).filter(|u| !u.is_empty()) {
            Some(url) => format!("- **Link:** {url}\n"),
            None => String::new(),
        };
        let template = format!(
            "# {display_title}\n\n- **Data:** {date} ({when})\n{link_line}\n## Pauta\n\n## Notas\n\n## Próximos passos\n- [ ] \n"
        );
        std::fs::write(&path, template).map_err(|e| e.to_string())?;
    }
    Ok((path, rel))
}

/// Saves a pasted image or dropped file into `attachments/` inside `root` without overwriting.
pub fn save_attachment(root: &Path, filename: &str, bytes: &[u8]) -> Result<String, String> {
    let clean: String = filename
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' })
        .collect();
    let base = clean.trim().trim_matches('.');
    if base.is_empty() {
        return Err("Invalid attachment filename".into());
    }
    let dir = root.join("attachments");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let candidate = collision_free_path(&dir, base);
    std::fs::write(&candidate, bytes).map_err(|e| e.to_string())?;
    let rel = candidate.strip_prefix(root).map_err(|e| e.to_string())?;
    Ok(rel.to_string_lossy().replace('\\', "/"))
}

fn collision_free_path(dir: &Path, filename: &str) -> PathBuf {
    let first = dir.join(filename);
    if !first.exists() {
        return first;
    }
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    for n in 2..1000u32 {
        let name = if ext.is_empty() { format!("{stem}-{n}") } else { format!("{stem}-{n}.{ext}") };
        let next = dir.join(&name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}-{}", Local::now().format("%H%M%S")))
}

/// Derives a clean, unique `.md` filename inside `root` from a note's first non-empty line.
pub fn unique_note_name(root: &Path, desired_title: &str) -> String {
    let raw_line = desired_title
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .trim_start_matches('#')
        .trim();
    let mut clean: String = raw_line
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    // Collapse consecutive spaces and strip trailing dots/spaces (Windows path rule).
    clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.trim_matches(|c: char| c == '.' || c.is_whitespace()).chars().take(64).collect();
    let base = if clean.trim().is_empty() {
        format!("Note {}", Local::now().format("%Y-%m-%d %H-%M"))
    } else {
        clean.trim().to_string()
    };

    let first = format!("{base}.md");
    if !root.join(&first).exists() {
        return first;
    }
    for n in 2..1000u32 {
        let cand = format!("{base} {n}.md");
        if !root.join(&cand).exists() {
            return cand;
        }
    }
    format!("{base} {}.md", Local::now().format("%H%M%S"))
}

/// Derives a collision-free `.canvas` filename inside `root`.
pub fn unique_canvas_name(root: &Path, desired: &str) -> String {
    let base = desired.trim().trim_end_matches(".canvas").trim();
    let base = if base.is_empty() { "Design Board" } else { base };
    let first = format!("{base}.canvas");
    if !root.join(&first).exists() {
        return first;
    }
    for n in 2..1000u32 {
        let cand = format!("{base} {n}.canvas");
        if !root.join(&cand).exists() {
            return cand;
        }
    }
    format!("{base} {}.canvas", Local::now().format("%H%M%S"))
}

/// One-time migration of legacy `data\notes.json` into the built-in `data\vault\` folder.
/// Never runs on custom Obsidian vaults selected by the user.
pub fn migrate_legacy_notes_if_needed(root: &Path) {
    if root != default_vault_dir() {
        return;
    }
    let marker = root.join(".aurari_migrated_notes");
    if marker.exists() {
        return;
    }
    let legacy = crate::notes::tidied(&kept::load::<Vec<crate::notes::Note>>(&data_dir().join("notes.json")));
    for note in &legacy {
        let rel = unique_note_name(root, note.title());
        let _ = write_note(root, &rel, &note.text);
    }
    let _ = std::fs::write(&marker, b"1");
}

/// Deletes a file inside `root` safely (rejecting path traversal).
pub fn delete_note(root: &Path, rel_path: &str) -> Result<(), String> {
    let path = safe_join(root, rel_path).ok_or_else(|| "Invalid vault path".to_string())?;
    if path.is_file() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Imports external files (`.md`, `.canvas`, images, PDFs, assets) into `root`.
/// Markdown & Canvas files are placed at `root`; attachments go into `attachments/`
/// and are referenced inside `Inbox.md` so they show up immediately in notes & graph.
pub fn import_files_into_vault(root: &Path, files: &[String]) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let mut imported = Vec::new();
    for src_str in files {
        let src = Path::new(src_str);
        if !src.is_file() {
            continue;
        }
        let Some(fname) = src.file_name().and_then(|n| n.to_str()) else { continue };
        let Ok(bytes) = std::fs::read(src) else { continue };
        let kind = FileKind::from_path(src);
        match kind {
            FileKind::Markdown | FileKind::Canvas => {
                let dst = collision_free_path(root, fname);
                if std::fs::write(&dst, &bytes).is_ok()
                    && let Ok(rel) = dst.strip_prefix(root)
                {
                    imported.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
            _ => {
                if let Ok(rel) = save_attachment(root, fname, &bytes) {
                    let link = if matches!(kind, FileKind::Image | FileKind::Pdf) {
                        format!("![[{rel}]]")
                    } else {
                        format!("[[{rel}]]")
                    };
                    let _ = append_quick_capture(root, &link);
                    imported.push(rel);
                }
            }
        }
    }
    if imported.is_empty() {
        Err("No files could be imported".into())
    } else {
        Ok(imported)
    }
}

/// Native Windows folder picker to connect any Obsidian or local Vault directory.
pub fn pick_vault_folder(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(tr("Choose Vault folder")));
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let ptr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = ptr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(ptr.0 as *const _));
        path
    }
}

/// Short display name of the active vault folder (e.g. `"vault"` or `"DesignVault"`).
pub fn vault_display_name(root: &Path) -> String {
    root.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Vault")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_vault_resolves_wikilinks_backlinks_and_graphs() {
        let dir = std::env::temp_dir().join(format!("aurari_vault_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("design")).unwrap();
        std::fs::create_dir_all(dir.join(".obsidian")).unwrap();
        // Hidden folder must be ignored
        std::fs::write(dir.join(".obsidian").join("secret.md"), "# Hidden").unwrap();

        write_note(&dir, "design/Grid", "# Grid Systems\nSee [[Color]] and #design/layout.\n![[ref.png]]\n").unwrap();
        write_note(&dir, "Color", "# Color Theory\nLinks back to [[Grid]] #design/color.\n").unwrap();
        save_attachment(&dir, "ref.png", b"PNG").unwrap();
        append_quick_capture(&dir, "Check Swiss typography [[Grid]]").unwrap();

        let idx = VaultIndex::scan(&dir);
        assert!(!idx.entries.iter().any(|e| e.rel_path.contains(".obsidian")));
        assert_eq!(idx.resolve_wikilink("Grid").unwrap().rel_path, "design/Grid.md");
        assert_eq!(idx.resolve_wikilink("ref.png").unwrap().rel_path, "attachments/ref.png");

        let backs = idx.backlinks("design/Grid.md");
        let back_paths: Vec<&str> = backs.iter().map(|e| e.rel_path.as_str()).collect();
        let expected_daily = format!("Diário/{}.md", Local::now().format("%Y-%m-%d"));
        assert!(back_paths.contains(&"Color.md"));
        assert!(back_paths.contains(&expected_daily.as_str()));

        let local = idx.graph_local("design/Grid.md", 1);
        assert_eq!(local.nodes.len(), 4); // Grid, Color, Daily note, ref.png
        assert!(local.edges.len() >= 3);

        let filtered = idx.graph_global(Some("#design/color"), None);
        assert_eq!(filtered.nodes.len(), 1);
        assert_eq!(filtered.nodes[0].id, "Color.md");

        // Path traversal must be rejected
        assert!(safe_join(&dir, "../escape.md").is_none());
        assert!(delete_note(&dir, "../escape.md").is_err());

        // Unique naming + Windows char sanitization
        assert_eq!(unique_note_name(&dir, "# Color: Study? / UI"), "Color Study UI.md");
        assert_eq!(unique_note_name(&dir, "# Color"), "Color 2.md");

        // Import external files (.md to root, image to attachments + Daily Note)
        let ext_src = dir.join("_src");
        std::fs::create_dir_all(&ext_src).unwrap();
        let src_md = ext_src.join("Imported.md");
        let src_img = ext_src.join("mood.png");
        std::fs::write(&src_md, "# Imported").unwrap();
        std::fs::write(&src_img, b"PNGDATA").unwrap();
        let added = import_files_into_vault(&dir, &[src_md.to_string_lossy().into(), src_img.to_string_lossy().into()]).unwrap();
        assert!(added.iter().any(|p| p == "Imported.md"));
        assert!(added.iter().any(|p| p == "attachments/mood.png"));
        let daily = std::fs::read_to_string(dir.join(&expected_daily)).unwrap();
        assert!(daily.contains("![[attachments/mood.png]]"));

        delete_note(&dir, "Imported.md").unwrap();
        assert!(!dir.join("Imported.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daily_note_quick_capture_and_meeting_note() {
        let dir = std::env::temp_dir().join(format!("aurari-daily-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let (daily_path, daily_rel) = ensure_daily_note(&dir).unwrap();
        assert!(daily_rel.starts_with("Diário/") && daily_rel.ends_with(".md"));
        let first = std::fs::read_to_string(&daily_path).unwrap();
        assert!(first.contains("## Tarefas") && first.contains("## Capturas"));

        // Idempotent second call preserves edits
        append_quick_capture(&dir, "ligar pro dentista").unwrap();
        let after = std::fs::read_to_string(&daily_path).unwrap();
        assert!(after.contains("ligar pro dentista"));
        let (again_path, _) = ensure_daily_note(&dir).unwrap();
        assert_eq!(again_path, daily_path);
        assert!(std::fs::read_to_string(&again_path).unwrap().contains("ligar pro dentista"));

        // Meeting note sanitizes filename & includes link
        let (meet_path, meet_rel) = ensure_meeting_note(&dir, "Daily: Design / Q1?", "14:30", Some("https://meet.google.com/abc-defg-hij")).unwrap();
        assert!(meet_rel.starts_with("Reuniões/"));
        assert!(!meet_rel.contains(':'));
        let mbody = std::fs::read_to_string(&meet_path).unwrap();
        assert!(mbody.contains("# Daily: Design / Q1?"));
        assert!(mbody.contains("https://meet.google.com/abc-defg-hij"));
        assert!(mbody.contains("## Pauta") && mbody.contains("## Próximos passos"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
