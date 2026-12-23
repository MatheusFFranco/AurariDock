//! Quicklinks for `Alt+Space` (`g`, `gh`, `yt`, `mdn`, `maps`, `tr` + user overrides
//! in `data\quicklinks.json`). Zero background threads, zero external crates.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::data_dir;
use crate::net::url_encode;

pub const QUICKLINKS_FILE: &str = "quicklinks.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quicklink {
    pub keyword: String,
    pub title: String,
    /// URL template using `{query}` placeholder for the URL-encoded search argument.
    pub url: String,
}

pub fn defaults() -> Vec<Quicklink> {
    vec![
        Quicklink { keyword: "g".into(), title: "Google".into(), url: "https://www.google.com/search?q={query}".into() },
        Quicklink { keyword: "gh".into(), title: "GitHub".into(), url: "https://github.com/search?q={query}".into() },
        Quicklink { keyword: "yt".into(), title: "YouTube".into(), url: "https://www.youtube.com/results?search_query={query}".into() },
        Quicklink { keyword: "mdn".into(), title: "MDN Web Docs".into(), url: "https://developer.mozilla.org/en-US/search?q={query}".into() },
        Quicklink { keyword: "maps".into(), title: "Google Maps".into(), url: "https://www.google.com/maps/search/{query}".into() },
        Quicklink { keyword: "tr".into(), title: "Google Tradutor".into(), url: "https://translate.google.com/?sl=auto&tl=pt&text={query}".into() },
    ]
}

/// Loads built-in quicklinks merged with optional `<dir>\quicklinks.json`.
/// User entries with the same keyword override built-ins cleanly.
pub fn load_from_dir(dir: &Path) -> Vec<Quicklink> {
    let mut links = defaults();
    let path = dir.join(QUICKLINKS_FILE);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return links;
    };
    let Ok(user) = serde_json::from_str::<Vec<Quicklink>>(&raw) else {
        return links;
    };
    for u in user {
        let kw = u.keyword.trim().to_ascii_lowercase();
        if kw.is_empty() || u.url.trim().is_empty() {
            continue;
        }
        let item = Quicklink { keyword: kw.clone(), title: u.title, url: u.url };
        if let Some(slot) = links.iter_mut().find(|l| l.keyword.eq_ignore_ascii_case(&kw)) {
            *slot = item;
        } else {
            links.push(item);
        }
    }
    links
}

pub fn load() -> Vec<Quicklink> {
    load_from_dir(&data_dir())
}

/// Matches `<keyword> <arg>` (case-insensitive) and returns `(link, arg, resolved_url)`.
pub fn match_query(query: &str, links: &[Quicklink]) -> Option<(Quicklink, String, String)> {
    let trimmed = query.trim();
    let (kw, arg) = trimmed.split_once(char::is_whitespace)?;
    let arg = arg.trim();
    if arg.is_empty() {
        return None;
    }
    let link = links.iter().find(|l| l.keyword.eq_ignore_ascii_case(kw))?.clone();
    let resolved = if link.url.contains("{query}") {
        link.url.replace("{query}", &url_encode(arg))
    } else {
        format!("{}{}", link.url, url_encode(arg))
    };
    Some((link, arg.to_string(), resolved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_include_six_quicklinks_and_match_encoded() {
        let links = defaults();
        assert_eq!(links.len(), 6);
        let (l, arg, url) = match_query("gh aurari dock", &links).expect("gh match");
        assert_eq!(l.keyword, "gh");
        assert_eq!(arg, "aurari dock");
        assert!(url.starts_with("https://github.com/search?q=aurari"));
        assert!(match_query("gh", &links).is_none());
        assert!(match_query("unknown test", &links).is_none());
    }

    #[test]
    fn user_json_overrides_and_extends_defaults() {
        let dir = std::env::temp_dir().join(format!("aurari-ql-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let json = r#"[
            {"keyword":"g","title":"DuckDuckGo","url":"https://duckduckgo.com/?q={query}"},
            {"keyword":"rs","title":"Rust Docs","url":"https://docs.rs/releases/search?query={query}"}
        ]"#;
        std::fs::write(dir.join(QUICKLINKS_FILE), json).unwrap();
        let links = load_from_dir(&dir);
        assert_eq!(links.len(), 7);
        assert_eq!(links[0].title, "DuckDuckGo");
        assert!(match_query("rs serde", &links).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
