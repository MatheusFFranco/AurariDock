//! Virtual sidebar subsections (groups) for Aurari Studio.
//! Stored locally in `data\studio_groups.json` keyed by normalized Vault root path,
//! so the user's Obsidian folder stays 100% clean with zero extra files on disk.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::{FileKind, VaultEntry};
use crate::config::data_dir;
use crate::kept;

pub const GROUPS_FILE: &str = "studio_groups.json";

/// Normalizes a Vault folder path for stable map lookup on Windows.
pub fn normalize_vault_key(root: &Path) -> String {
    root.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioGroupsStore {
    #[serde(default)]
    pub vaults: BTreeMap<String, VaultGroups>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultGroups {
    #[serde(default)]
    pub groups: Vec<VirtualGroup>,
    #[serde(default)]
    pub root_order: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidebarRow {
    GroupHeader { id: String, name: String, collapsed: bool, count: usize },
    Entry { rel_path: String, group_id: Option<String> },
}

fn new_group_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("grp-{ms:x}-{n}")
}

impl StudioGroupsStore {
    pub fn load_from(path: &Path) -> Self {
        kept::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        kept::write(path, json)
    }

    pub fn load_for_vault(root: &Path) -> VaultGroups {
        let store = Self::load_from(&data_dir().join(GROUPS_FILE));
        store.vaults.get(&normalize_vault_key(root)).cloned().unwrap_or_default()
    }

    pub fn save_for_vault(root: &Path, vg: &VaultGroups) {
        let path = data_dir().join(GROUPS_FILE);
        let mut store = Self::load_from(&path);
        let key = normalize_vault_key(root);
        if vg.groups.is_empty() && vg.root_order.is_empty() {
            store.vaults.remove(&key);
        } else {
            store.vaults.insert(key, vg.clone());
        }
        let _ = store.save_to(&path);
    }
}

impl VaultGroups {
    pub fn create_group(&mut self, name: &str) -> String {
        let clean = name.trim();
        let label = if clean.is_empty() {
            format!("Grupo {}", self.groups.len() + 1)
        } else {
            clean.to_string()
        };
        let id = new_group_id();
        self.groups.push(VirtualGroup {
            id: id.clone(),
            name: label,
            collapsed: false,
            items: Vec::new(),
        });
        id
    }

    pub fn rename_group(&mut self, id: &str, name: &str) {
        let clean = name.trim();
        if clean.is_empty() {
            return;
        }
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            g.name = clean.to_string();
        }
    }

    pub fn toggle_collapse(&mut self, id: &str) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            g.collapsed = !g.collapsed;
        }
    }

    /// Removes a virtual group without touching any files on disk; its items return to root.
    pub fn delete_group(&mut self, id: &str) {
        let Some(pos) = self.groups.iter().position(|g| g.id == id) else { return };
        let removed = self.groups.remove(pos);
        for rel in removed.items {
            if !self.root_order.contains(&rel) {
                self.root_order.push(rel);
            }
        }
    }

    pub fn move_group_step(&mut self, id: &str, delta: isize) {
        let Some(pos) = self.groups.iter().position(|g| g.id == id) else { return };
        let next = (pos as isize + delta).clamp(0, (self.groups.len().saturating_sub(1)) as isize) as usize;
        if next != pos {
            let g = self.groups.remove(pos);
            self.groups.insert(next, g);
        }
    }

    pub fn group_of(&self, rel_path: &str) -> Option<&str> {
        self.groups
            .iter()
            .find(|g| g.items.iter().any(|p| p == rel_path))
            .map(|g| g.id.as_str())
    }

    /// Moves `rel_path` into `target_group` (`None` = root), optionally inserting before `before_rel`.
    pub fn move_item_to_group(&mut self, rel_path: &str, target_group: Option<&str>, before_rel: Option<&str>) {
        if before_rel == Some(rel_path) {
            return;
        }
        // Remove from every group and root_order first so no duplicates exist.
        for g in &mut self.groups {
            g.items.retain(|p| p != rel_path);
        }
        self.root_order.retain(|p| p != rel_path);

        let dest = match target_group.and_then(|gid| self.groups.iter_mut().find(|g| g.id == gid)) {
            Some(g) => {
                g.collapsed = false;
                &mut g.items
            }
            None => &mut self.root_order,
        };
        if let Some(before) = before_rel
            && let Some(idx) = dest.iter().position(|p| p == before)
        {
            dest.insert(idx, rel_path.to_string());
        } else {
            dest.push(rel_path.to_string());
        }
    }

    /// Moves `rel_path` up (`-1`) or down (`+1`) inside its current group or root list.
    pub fn move_item_step(&mut self, rel_path: &str, delta: isize) {
        let list = if let Some(g) = self.groups.iter_mut().find(|g| g.items.iter().any(|p| p == rel_path)) {
            &mut g.items
        } else {
            if !self.root_order.iter().any(|p| p == rel_path) {
                self.root_order.push(rel_path.to_string());
            }
            &mut self.root_order
        };
        let Some(pos) = list.iter().position(|p| p == rel_path) else { return };
        let next = (pos as isize + delta).clamp(0, (list.len().saturating_sub(1)) as isize) as usize;
        if next != pos {
            list.swap(pos, next);
        }
    }

    /// Removes paths that no longer exist in the Vault index. Returns true if anything changed.
    pub fn prune_missing(&mut self, live: &HashSet<&str>) -> bool {
        let mut changed = false;
        for g in &mut self.groups {
            let before = g.items.len();
            g.items.retain(|p| live.contains(p.as_str()));
            if g.items.len() != before {
                changed = true;
            }
        }
        let before = self.root_order.len();
        self.root_order.retain(|p| live.contains(p.as_str()));
        if self.root_order.len() != before {
            changed = true;
        }
        changed
    }

    /// Ensures every ungrouped live entry is reflected in `root_order` before step reordering.
    pub fn sync_root_order(&mut self, entries: &[&VaultEntry]) {
        let grouped: HashSet<&str> = self
            .groups
            .iter()
            .flat_map(|g| g.items.iter().map(String::as_str))
            .collect();
        for e in entries {
            if !matches!(e.kind, FileKind::Markdown | FileKind::Canvas) {
                continue;
            }
            if !grouped.contains(e.rel_path.as_str()) && !self.root_order.iter().any(|p| p == &e.rel_path) {
                self.root_order.push(e.rel_path.clone());
            }
        }
    }

    /// Builds the ordered flat list of sidebar rows (group headers + visible entries).
    pub fn build_rows(&self, entries: &[&VaultEntry]) -> Vec<SidebarRow> {
        let live: HashSet<&str> = entries
            .iter()
            .filter(|e| matches!(e.kind, FileKind::Markdown | FileKind::Canvas))
            .map(|e| e.rel_path.as_str())
            .collect();

        let mut rows = Vec::new();
        let mut placed: HashSet<&str> = HashSet::new();

        for g in &self.groups {
            let members: Vec<&str> = g
                .items
                .iter()
                .map(String::as_str)
                .filter(|p| live.contains(*p))
                .collect();
            for &m in &members {
                placed.insert(m);
            }
            rows.push(SidebarRow::GroupHeader {
                id: g.id.clone(),
                name: g.name.clone(),
                collapsed: g.collapsed,
                count: members.len(),
            });
            if !g.collapsed {
                for m in members {
                    rows.push(SidebarRow::Entry {
                        rel_path: m.to_string(),
                        group_id: Some(g.id.clone()),
                    });
                }
            }
        }

        // Ungrouped entries in saved root_order first, then any newly discovered entries.
        for p in &self.root_order {
            if live.contains(p.as_str()) && placed.insert(p.as_str()) {
                rows.push(SidebarRow::Entry {
                    rel_path: p.clone(),
                    group_id: None,
                });
            }
        }
        for e in entries {
            if matches!(e.kind, FileKind::Markdown | FileKind::Canvas) && placed.insert(e.rel_path.as_str()) {
                rows.push(SidebarRow::Entry {
                    rel_path: e.rel_path.clone(),
                    group_id: None,
                });
            }
        }

        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(rel: &str, kind: FileKind) -> VaultEntry {
        let stem = rel.trim_end_matches(".md").trim_end_matches(".canvas");
        VaultEntry {
            rel_path: rel.into(),
            stem: stem.into(),
            title: stem.into(),
            kind,
            size_bytes: 0,
            modified_ms: 0,
            tags: Vec::new(),
            out_links: Vec::new(),
            embeds: Vec::new(),
            excerpt: String::new(),
        }
    }

    #[test]
    fn groups_create_rename_collapse_move_and_safe_delete() {
        let e1 = entry("a.md", FileKind::Markdown);
        let e2 = entry("b.canvas", FileKind::Canvas);
        let e3 = entry("c.md", FileKind::Markdown);
        let all = [&e1, &e2, &e3];

        let mut vg = VaultGroups::default();
        let g1 = vg.create_group("Design");
        vg.rename_group(&g1, "Design System");
        vg.move_item_to_group("a.md", Some(&g1), None);
        vg.move_item_to_group("b.canvas", Some(&g1), Some("a.md"));

        let rows = vg.build_rows(&all);
        assert_eq!(rows.len(), 4);
        assert!(matches!(&rows[0], SidebarRow::GroupHeader { name, count: 2, collapsed: false, .. } if name == "Design System"));
        assert!(matches!(&rows[1], SidebarRow::Entry { rel_path, group_id: Some(_) } if rel_path == "b.canvas"));
        assert!(matches!(&rows[2], SidebarRow::Entry { rel_path, group_id: Some(_) } if rel_path == "a.md"));
        assert!(matches!(&rows[3], SidebarRow::Entry { rel_path, group_id: None } if rel_path == "c.md"));

        vg.toggle_collapse(&g1);
        let collapsed = vg.build_rows(&all);
        assert_eq!(collapsed.len(), 2); // header + c.md

        vg.delete_group(&g1);
        let after = vg.build_rows(&all);
        assert_eq!(after.len(), 3);
        assert!(after.iter().all(|r| matches!(r, SidebarRow::Entry { group_id: None, .. })));
    }

    #[test]
    fn prune_missing_and_store_round_trip() {
        let mut vg = VaultGroups::default();
        let g = vg.create_group("Work");
        vg.move_item_to_group("keep.md", Some(&g), None);
        vg.move_item_to_group("gone.md", Some(&g), None);
        let live: HashSet<&str> = ["keep.md"].into_iter().collect();
        assert!(vg.prune_missing(&live));
        assert_eq!(vg.groups[0].items, vec!["keep.md"]);

        let dir = std::env::temp_dir().join(format!("aurari-groups-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(GROUPS_FILE);
        let mut store = StudioGroupsStore::default();
        store.vaults.insert(normalize_vault_key(Path::new(r"C:\MyVault\")), vg.clone());
        store.save_to(&path).unwrap();

        let loaded = StudioGroupsStore::load_from(&path);
        assert_eq!(loaded.vaults.get("c:/myvault"), Some(&vg));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
