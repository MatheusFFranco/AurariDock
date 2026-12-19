//! Persistent quick text snippets shared between Clipboard popover and Quick Search.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::kept;

/// Maximum number of saved snippets kept in `data\snippets.json`.
const MAX_SNIPPETS: usize = 64;

/// A reusable text snippet users can insert in one click.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub keyword: String,
    pub body: String,
}

fn path() -> PathBuf {
    crate::config::data_dir().join("snippets.json")
}

/// Loads saved snippets from `data\snippets.json`.
pub fn load() -> Vec<Snippet> {
    kept::read(&path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Persists snippets atomically to `data\snippets.json`.
pub fn save(list: &[Snippet]) {
    if let Ok(json) = serde_json::to_vec_pretty(list) {
        let _ = kept::write(&path(), json);
    }
}

/// Generates a clean short title from the first non-empty line of `body`.
fn auto_title(body: &str) -> String {
    let first = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Snippet");
    let mut s: String = first.chars().take(32).collect();
    if first.chars().count() > 32 {
        s.push('…');
    }
    s
}

/// Adds a snippet (deduplicating identical bodies by promoting/updating) and saves.
pub fn add_from_text_in(list: &mut Vec<Snippet>, title: Option<&str>, body: &str) -> bool {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(pos) = list.iter().position(|s| s.body == trimmed) {
        let mut existing = list.remove(pos);
        if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
            existing.title = t.to_string();
        }
        list.insert(0, existing);
        return true;
    }
    let next_id = list.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    let title = title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map_or_else(|| auto_title(trimmed), str::to_string);
    list.insert(
        0,
        Snippet {
            id: next_id,
            title,
            keyword: String::new(),
            body: trimmed.to_string(),
        },
    );
    if list.len() > MAX_SNIPPETS {
        list.truncate(MAX_SNIPPETS);
    }
    true
}

/// Adds a snippet to disk and returns the updated list.
pub fn add_from_text(title: Option<&str>, body: &str) -> Vec<Snippet> {
    let mut list = load();
    if add_from_text_in(&mut list, title, body) {
        save(&list);
    }
    list
}

/// Removes a snippet by `id` from disk and returns the updated list.
pub fn remove(id: u64) -> Vec<Snippet> {
    let mut list = load();
    list.retain(|s| s.id != id);
    save(&list);
    list
}

/// Filters snippets matching query `q` across title, keyword, and body (case-insensitive).
pub fn search<'a>(list: &'a [Snippet], q: &str) -> Vec<&'a Snippet> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return list.iter().collect();
    }
    list.iter()
        .filter(|s| {
            s.title.to_lowercase().contains(&q)
                || s.keyword.to_lowercase().contains(&q)
                || s.body.to_lowercase().contains(&q)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_dedup_remove_and_search_snippets() {
        let mut list = Vec::new();
        assert!(add_from_text_in(&mut list, None, "Hello world\nSecond line"));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Hello world");

        assert!(add_from_text_in(&mut list, Some("Email"), "name@example.com"));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "Email");

        // Deduplicating promotes existing body instead of duplicating.
        assert!(add_from_text_in(&mut list, Some("Greeting"), "Hello world\nSecond line"));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "Greeting");

        // Blank body ignored.
        assert!(!add_from_text_in(&mut list, None, "   \n  "));
        assert_eq!(list.len(), 2);

        // Search matches title and body.
        assert_eq!(search(&list, "example").len(), 1);
        assert_eq!(search(&list, "greet").len(), 1);
        assert_eq!(search(&list, "nonexistent").len(), 0);
    }
}
