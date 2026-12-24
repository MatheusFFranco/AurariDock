//! Native Google Calendar OAuth 2.0 + PKCE sync (read & write events).
//!
//! Uses `https://www.googleapis.com/auth/calendar.events` (Google Sensitive scope —
//! supports reading, creating and deleting events synced with your phone, with NO
//! paid CASA security audit). Refresh tokens and client secrets are encrypted
//! locally per Windows account using DPAPI (`clipboard::secret`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::calendar::dates::Day;
use crate::calendar::feeds;
use crate::calendar::ics::Event;
use crate::calendar::words::DAY_MIN;
use crate::clipboard::secret;
use crate::config::data_dir;
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::net::{self, Net, url_encode};
use crate::{kept, log};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const EVENTS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";
const SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";
const SYNC_EVERY: Duration = Duration::from_secs(10 * 60);
const OAUTH_TIMEOUT: Duration = Duration::from_secs(180);

/// Optional bundled Desktop OAuth credentials (compile-time env vars for 1-click commercial builds).
const BUNDLED_CLIENT_ID: Option<&str> = option_env!("AURARI_GOOGLE_CLIENT_ID");
const BUNDLED_CLIENT_SECRET: Option<&str> = option_env!("AURARI_GOOGLE_CLIENT_SECRET");

/// Stored on disk in `data\google_calendar.json` with sensitive fields DPAPI-sealed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct StoredAuth {
    client_id: String,
    /// DPAPI-sealed optional client secret (Google Desktop OAuth apps issue one).
    client_secret: String,
    /// DPAPI-sealed OAuth 2.0 refresh token.
    refresh_token: String,
    /// Connected account label, if known.
    email: String,
    /// True once authorized with `calendar.events` (read + write).
    #[serde(default)]
    writable: bool,
}

/// Live connection state shown in Settings and Calendar popover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OAuthStatus {
    #[default]
    Disconnected,
    /// Client ID saved, waiting for the user to click Connect.
    ReadyToConnect,
    /// Browser opened; listening on `127.0.0.1` for Google's redirect.
    WaitingBrowser,
    /// Synced and active.
    Connected { events: usize },
    /// Last attempt failed with a short reason.
    Error(String),
}

struct Shared {
    loaded: bool,
    auth: StoredAuth,
    access_token: Option<(String, Instant)>,
    status: OAuthStatus,
    /// Maps `(start_min, title)` -> Google Calendar `event.id` for deleting/updating events.
    event_ids: Option<HashMap<(i64, String), String>>,
}

static STATE: Mutex<Shared> = Mutex::new(Shared {
    loaded: false,
    auth: StoredAuth {
        client_id: String::new(),
        client_secret: String::new(),
        refresh_token: String::new(),
        email: String::new(),
        writable: false,
    },
    access_token: None,
    status: OAuthStatus::Disconnected,
    event_ids: None,
});

static WAKE: OnceLock<Mutex<std::sync::mpsc::Sender<()>>> = OnceLock::new();
static TX: OnceLock<EventSender> = OnceLock::new();

fn file_path() -> PathBuf {
    data_dir().join("google_calendar.json")
}

/// Checks bundled compile-time env vars or an adjacent `google_oauth_client.json` / `client_secret*.json`.
fn discover_bundled_client() -> Option<(String, String)> {
    if let Some(id) = BUNDLED_CLIENT_ID.map(str::trim).filter(|s| !s.is_empty()) {
        let sec = BUNDLED_CLIENT_SECRET.map(str::trim).unwrap_or("").to_string();
        return Some((id.to_string(), sec));
    }
    let mut dirs = vec![data_dir()];
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        dirs.push(parent.to_path_buf());
    }
    for dir in dirs {
        let direct = dir.join("google_oauth_client.json");
        if let Ok(txt) = std::fs::read_to_string(&direct)
            && let Some(pair) = parse_client_paste(&txt)
        {
            return Some(pair);
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str())
                    && name.starts_with("client_secret")
                    && name.ends_with(".json")
                    && let Ok(txt) = std::fs::read_to_string(&p)
                    && let Some(pair) = parse_client_paste(&txt)
                {
                    return Some(pair);
                }
            }
        }
    }
    None
}

fn state() -> std::sync::MutexGuard<'static, Shared> {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !s.loaded {
        let mut kept_auth: StoredAuth = kept::load(&file_path());
        if kept_auth.client_id.is_empty()
            && let Some((id, sec)) = discover_bundled_client()
        {
            kept_auth.client_id = id;
            if !sec.is_empty() {
                kept_auth.client_secret = secret::seal(&sec).unwrap_or_default();
            }
        }
        if !kept_auth.refresh_token.is_empty() && !kept_auth.client_id.is_empty() {
            s.status = OAuthStatus::Connected { events: 0 };
        } else if !kept_auth.client_id.is_empty() {
            s.status = OAuthStatus::ReadyToConnect;
        }
        s.auth = kept_auth;
        s.loaded = true;
    }
    s
}

fn save(auth: &StoredAuth) {
    if let Err(e) = kept::save(&file_path(), auth) {
        log::debug(&format!("google_calendar save failed: {e}"));
    }
}

pub fn status() -> OAuthStatus {
    state().status.clone()
}

pub fn has_client_id() -> bool {
    !state().auth.client_id.is_empty()
}

pub fn is_connected() -> bool {
    let s = state();
    !s.auth.client_id.is_empty() && !s.auth.refresh_token.is_empty()
}

pub fn can_write() -> bool {
    let s = state();
    !s.auth.client_id.is_empty() && !s.auth.refresh_token.is_empty() && s.auth.writable
}

/// Returns the Google Calendar event id if `(start_min, title)` was synced via OAuth.
pub fn google_event_id(start_min: i64, title: &str) -> Option<String> {
    let s = state();
    s.event_ids.as_ref()?.get(&(start_min, title.to_string())).cloned()
}

/// Parses Google Cloud Desktop OAuth JSON (`{"installed":{...}}` / `{"web":{...}}`),
/// flat JSON, or any text containing a `*.apps.googleusercontent.com` Client ID
/// (and optional `GOCSPX-...` Client Secret). Strips UTF-8 BOM automatically.
pub fn parse_client_paste(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(start) = trimmed.find('{')
        && let Some(end) = trimmed.rfind('}')
        && end > start
        && let Ok(v) = serde_json::from_str::<Value>(&trimmed[start..=end])
    {
        let obj = v.get("installed").or_else(|| v.get("web")).unwrap_or(&v);
        if let Some(id) = obj.get("client_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            let sec = obj.get("client_secret").and_then(Value::as_str).unwrap_or("").trim().to_string();
            return Some((id.to_string(), sec));
        }
    }
    // Forgiving extraction from any pasted lines (e.g. copied directly from Google Cloud Console UI)
    let tokens: Vec<&str> = trimmed
        .split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>')))
        .filter(|t| !t.is_empty())
        .collect();
    if let Some(id) = tokens.iter().copied().find(|t| t.contains(".apps.googleusercontent.com")) {
        let sec = tokens
            .iter()
            .copied()
            .find(|t| t.starts_with("GOCSPX-") || (*t != id && t.len() >= 18 && !t.contains('.') && !t.contains(':')))
            .unwrap_or("");
        return Some((id.to_string(), sec.to_string()));
    }
    None
}

/// Reads a `.json` file from disk and saves + DPAPI-seals the OAuth Desktop client credentials.
pub fn save_client_from_file(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read JSON file: {e}"))?;
    save_client_from_paste(&text)
}

/// Accepts either clipboard text (JSON, file path, or client_id) or copied Explorer `.json` files (`CF_HDROP`).
pub fn save_client_from_clipboard(text: &str, files: &[String]) -> Result<(), String> {
    for f in files {
        let p = Path::new(f);
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && p.is_file() {
            return save_client_from_file(p);
        }
    }
    let maybe_path = text.trim_start_matches('\u{FEFF}').trim().trim_matches('"');
    if maybe_path.ends_with(".json") || maybe_path.ends_with(".JSON") {
        let p = Path::new(maybe_path);
        if p.is_file() {
            return save_client_from_file(p);
        }
    }
    save_client_from_paste(text)
}

/// Stores Google OAuth client credentials (sealing `client_secret` via Windows DPAPI).
pub fn save_client_from_paste(text: &str) -> Result<(), String> {
    let Some((id, sec)) = parse_client_paste(text) else {
        return Err(tr("No Google OAuth JSON found. Use Import JSON or copy the client_secret JSON file.").into());
    };
    let sealed_sec = if sec.is_empty() {
        String::new()
    } else {
        secret::seal(&sec).ok_or_else(|| "Windows DPAPI refused to seal secret".to_string())?
    };
    let mut s = state();
    s.auth.client_id = id;
    s.auth.client_secret = sealed_sec;
    if s.auth.refresh_token.is_empty() {
        s.status = OAuthStatus::ReadyToConnect;
    }
    save(&s.auth);
    Ok(())
}

/// Disconnects Google Calendar, clears stored refresh token, and drops synced Google events.
pub fn disconnect(tx: &EventSender) {
    {
        let mut s = state();
        s.auth.refresh_token.clear();
        s.auth.email.clear();
        s.access_token = None;
        s.status = if s.auth.client_id.is_empty() {
            OAuthStatus::Disconnected
        } else {
            OAuthStatus::ReadyToConnect
        };
        save(&s.auth);
    }
    feeds::set_google_events(Vec::new());
    tx.send(AppEvent::CalendarsChanged);
}

/// Disconnects Google Calendar using the global event sender (for Settings UI).
pub fn disconnect_default() {
    if let Some(tx) = TX.get() {
        disconnect(tx);
    } else {
        let mut s = state();
        s.auth.refresh_token.clear();
        s.auth.email.clear();
        s.access_token = None;
        s.status = if s.auth.client_id.is_empty() { OAuthStatus::Disconnected } else { OAuthStatus::ReadyToConnect };
        save(&s.auth);
        feeds::set_google_events(Vec::new());
    }
}

/// Starts the background sync thread once (parks at 0% CPU when disconnected).
pub fn start(tx: EventSender) {
    let _ = TX.set(tx.clone());
    if WAKE.get().is_some() {
        return;
    }
    let (wtx, wrx) = std::sync::mpsc::channel();
    if WAKE.set(Mutex::new(wtx)).is_err() {
        return;
    }
    net::spawn("gcal-sync", move || {
        let mut last_sync: Option<Instant> = None;
        loop {
            if is_connected() && last_sync.is_none_or(|t| t.elapsed() >= SYNC_EVERY) {
                sync_once(&tx);
                last_sync = Some(Instant::now());
            }
            match wrx.recv_timeout(Duration::from_secs(60)) {
                Ok(()) => last_sync = None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

/// Wakes the sync thread to pull fresh Google Calendar events immediately.
pub fn sync_now() {
    if let Some(w) = WAKE.get() {
        let _ = w.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }
}

/// Launches the browser OAuth 2.0 + PKCE loopback flow using the global sender (for Settings UI).
pub fn begin_oauth_default() {
    if let Some(tx) = TX.get() {
        begin_oauth(tx.clone());
    }
}

/// Launches the browser OAuth 2.0 + PKCE loopback flow off the UI thread.
pub fn begin_oauth(tx: EventSender) {
    let (client_id, client_secret) = {
        let mut s = state();
        if s.auth.client_id.is_empty() {
            s.status = OAuthStatus::Error("Missing Google OAuth Client ID".into());
            return;
        }
        s.status = OAuthStatus::WaitingBrowser;
        let sec = if s.auth.client_secret.is_empty() {
            String::new()
        } else {
            secret::unseal(&s.auth.client_secret).unwrap_or_default()
        };
        (s.auth.client_id.clone(), sec)
    };

    net::spawn("gcal-oauth", move || {
        match run_oauth_flow(&client_id, &client_secret) {
            Ok((access, refresh)) => {
                let sealed_refresh = secret::seal(&refresh).unwrap_or_default();
                {
                    let mut s = state();
                    s.auth.refresh_token = sealed_refresh;
                    s.auth.writable = true;
                    s.access_token = Some((access, Instant::now() + Duration::from_secs(3000)));
                    s.status = OAuthStatus::Connected { events: 0 };
                    save(&s.auth);
                }
                sync_once(&tx);
            }
            Err(e) => {
                log::debug(&format!("google_calendar oauth failed: {e}"));
                state().status = OAuthStatus::Error(e);
                tx.send(AppEvent::CalendarsChanged);
            }
        }
    });
}

/// Creates a new event in the user's primary Google Calendar (syncing immediately to their phone).
pub fn create_event(title: String, start_min: i64, duration_min: i64, all_day: bool) {
    let Some(tx) = TX.get().cloned() else { return };
    let end_min = start_min + duration_min.max(15);
    // Optimistically add to UI right away so it feels instant.
    let optimistic = Event {
        title: Arc::from(title.as_str()),
        start: start_min,
        end: if all_day { start_min + DAY_MIN } else { end_min },
        all_day,
        meeting_url: None,
    };
    feeds::add_google_event_local(optimistic);
    tx.send(AppEvent::CalendarsChanged);

    net::spawn("gcal-create", move || {
        let res = (|| -> Result<(), String> {
            let token = ensure_access_token()?;
            let payload = build_event_json(&title, start_min, end_min, all_day)?;
            let net = Net::new().map_err(|e| e.to_string())?;
            let created = net.post_json_bearer(EVENTS_URL, &token, &payload).map_err(|e| e.to_string())?;
            if created.is_none() {
                return Err("Google Calendar rejected write (reconnect to grant write access)".into());
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                sync_once(&tx);
                tx.send(AppEvent::Note {
                    glyph: '\u{E787}',
                    title: tr("Google Calendar").to_string(),
                    detail: title,
                });
            }
            Err(e) => {
                log::debug(&format!("google_calendar create failed: {e}"));
                feeds::remove_google_event_local(start_min, &title);
                tx.send(AppEvent::CalendarsChanged);
                tx.send(AppEvent::Note {
                    glyph: '\u{E783}',
                    title: tr("Google Calendar").to_string(),
                    detail: tr("Couldn't save event — reconnect Google Calendar").to_string(),
                });
            }
        }
    });
}

/// Deletes a synced Google Calendar event by `(start_min, title)`.
pub fn delete_event(start_min: i64, title: String) {
    let Some(id) = google_event_id(start_min, &title) else { return };
    let Some(tx) = TX.get().cloned() else { return };
    feeds::remove_google_event_local(start_min, &title);
    tx.send(AppEvent::CalendarsChanged);

    net::spawn("gcal-delete", move || {
        let res = (|| -> Result<bool, String> {
            let token = ensure_access_token()?;
            let url = format!("{EVENTS_URL}/{}", url_encode(&id));
            let net = Net::new().map_err(|e| e.to_string())?;
            net.delete_bearer(&url, &token).map_err(|e| e.to_string())
        })();
        match res {
            Ok(true) => sync_once(&tx),
            Ok(false) | Err(_) => {
                sync_once(&tx);
                tx.send(AppEvent::Note {
                    glyph: '\u{E783}',
                    title: tr("Google Calendar").to_string(),
                    detail: tr("Couldn't delete event — reconnect Google Calendar").to_string(),
                });
            }
        }
    });
}

/// Builds a Google Calendar v3 `events.insert` JSON body from local minutes since 1970.
pub fn build_event_json(title: &str, start_min: i64, end_min: i64, all_day: bool) -> Result<String, String> {
    let body = if all_day {
        let s = Day::from_number(start_min.div_euclid(DAY_MIN));
        let e = Day::from_number(end_min.div_euclid(DAY_MIN).max(s.number() + 1));
        serde_json::json!({
            "summary": title,
            "start": { "date": format!("{:04}-{:02}-{:02}", s.year, s.month, s.day) },
            "end": { "date": format!("{:04}-{:02}-{:02}", e.year, e.month, e.day) },
        })
    } else {
        let s_rfc = local_min_to_rfc3339(start_min).ok_or("invalid start time")?;
        let e_rfc = local_min_to_rfc3339(end_min.max(start_min + 15)).ok_or("invalid end time")?;
        serde_json::json!({
            "summary": title,
            "start": { "dateTime": s_rfc },
            "end": { "dateTime": e_rfc },
        })
    };
    Ok(body.to_string())
}

fn local_min_to_rfc3339(min: i64) -> Option<String> {
    let day = Day::from_number(min.div_euclid(DAY_MIN));
    let rem = min.rem_euclid(DAY_MIN) as u32;
    let naive = NaiveDate::from_ymd_opt(day.year, u32::from(day.month), u32::from(day.day))?
        .and_hms_opt(rem / 60, rem % 60, 0)?;
    let dt = Local.from_local_datetime(&naive).earliest()?;
    Some(dt.to_rfc3339())
}

fn run_oauth_flow(client_id: &str, client_secret: &str) -> Result<(String, String), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("loopback bind failed: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let verifier = generate_verifier()?;
    let challenge = pkce_challenge(&verifier);
    let csrf = random_b64url::<18>()?;

    let url = format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&code_challenge={}&code_challenge_method=S256&state={}",
        url_encode(client_id),
        url_encode(&redirect_uri),
        url_encode(SCOPE),
        url_encode(&challenge),
        url_encode(&csrf),
    );
    crate::controls::system::open(&url);

    let deadline = Instant::now() + OAUTH_TIMEOUT;
    let code = loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if let Some((got_code, got_state)) = parse_callback_request(&req) {
                    let ok = got_state == csrf;
                    let (status_line, html) = if ok {
                        (
                            "HTTP/1.1 200 OK",
                            "<html><body style='font-family:Segoe UI,sans-serif;background:#111;color:#fff;text-align:center;padding:60px'><h2>Aurari Dock connected to Google Calendar</h2><p>You can close this tab.</p></body></html>",
                        )
                    } else {
                        (
                            "HTTP/1.1 403 Forbidden",
                            "<html><body style='font-family:Segoe UI,sans-serif;background:#111;color:#ff6b6b;text-align:center;padding:60px'><h2>OAuth validation failed</h2><p>Please try signing in again from Settings.</p></body></html>",
                        )
                    };
                    let resp = format!("{status_line}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
                    let _ = stream.write_all(resp.as_bytes());
                    if ok {
                        break got_code;
                    }
                    return Err("OAuth state mismatch".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("Timed out waiting for Google sign-in".into());
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(e) => return Err(format!("loopback accept failed: {e}")),
        }
    };

    let net = Net::new().map_err(|e| e.to_string())?;
    let mut form: Vec<(&str, &str)> = vec![
        ("code", &code),
        ("client_id", client_id),
        ("redirect_uri", &redirect_uri),
        ("grant_type", "authorization_code"),
        ("code_verifier", &verifier),
    ];
    if !client_secret.is_empty() {
        form.push(("client_secret", client_secret));
    }
    let json = net
        .post_form(TOKEN_URL, &form)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Google token endpoint returned empty response".to_string())?;
    if let Some(err) = json.get("error").and_then(Value::as_str) {
        return Err(format!("Google OAuth error: {err}"));
    }
    let access = json.get("access_token").and_then(Value::as_str).ok_or("missing access_token")?.to_string();
    let refresh = json.get("refresh_token").and_then(Value::as_str).ok_or("missing refresh_token")?.to_string();
    Ok((access, refresh))
}

fn ensure_access_token() -> Result<String, String> {
    let (client_id, client_secret, refresh_token) = {
        let s = state();
        if let Some((tok, exp)) = &s.access_token
            && Instant::now() < *exp
        {
            return Ok(tok.clone());
        }
        let refresh = secret::unseal(&s.auth.refresh_token).ok_or("DPAPI could not unseal refresh token")?;
        let sec = if s.auth.client_secret.is_empty() {
            String::new()
        } else {
            secret::unseal(&s.auth.client_secret).unwrap_or_default()
        };
        (s.auth.client_id.clone(), sec, refresh)
    };
    let net = Net::new().map_err(|e| e.to_string())?;
    let mut form: Vec<(&str, &str)> = vec![
        ("client_id", &client_id),
        ("refresh_token", &refresh_token),
        ("grant_type", "refresh_token"),
    ];
    if !client_secret.is_empty() {
        form.push(("client_secret", &client_secret));
    }
    let json = net
        .post_form(TOKEN_URL, &form)
        .map_err(|e| e.to_string())?
        .ok_or("refresh request returned empty body")?;
    let access = json.get("access_token").and_then(Value::as_str).ok_or("token refresh failed")?.to_string();
    let expires_in = json.get("expires_in").and_then(Value::as_u64).unwrap_or(3000).saturating_sub(120);
    state().access_token = Some((access.clone(), Instant::now() + Duration::from_secs(expires_in)));
    Ok(access)
}

fn sync_once(tx: &EventSender) {
    let token = match ensure_access_token() {
        Ok(t) => t,
        Err(e) => {
            log::debug(&format!("google_calendar token refresh failed: {e}"));
            return;
        }
    };
    let now = Utc::now();
    let time_min = (now - chrono::Duration::days(7)).to_rfc3339();
    let time_max = (now + chrono::Duration::days(90)).to_rfc3339();
    let url = format!(
        "{EVENTS_URL}?singleEvents=true&orderBy=startTime&maxResults=250&timeMin={}&timeMax={}",
        url_encode(&time_min),
        url_encode(&time_max),
    );
    let res = Net::new().and_then(|n| n.json_bearer(&url, &token));
    match res {
        Ok(Some(json)) => {
            let (events, ids) = parse_google_events_with_ids(&json);
            let count = events.len();
            feeds::set_google_events(events);
            {
                let mut s = state();
                s.event_ids = Some(ids);
                s.status = OAuthStatus::Connected { events: count };
            }
            tx.send(AppEvent::CalendarsChanged);
        }
        Ok(None) => log::debug("google_calendar: HTTP error fetching events"),
        Err(e) => log::debug(&format!("google_calendar sync failed: {e}")),
    }
}

/// Parses Google Calendar v3 `events.list` JSON into local-minute `Event` items.
pub fn parse_google_events(v: &Value) -> Vec<Event> {
    parse_google_events_with_ids(v).0
}

fn parse_google_events_with_ids(v: &Value) -> (Vec<Event>, HashMap<(i64, String), String>) {
    let Some(items) = v.get("items").and_then(Value::as_array) else {
        return (Vec::new(), HashMap::new());
    };
    let mut out = Vec::new();
    let mut ids = HashMap::new();
    for item in items {
        if item.get("status").and_then(Value::as_str) == Some("cancelled") {
            continue;
        }
        let google_id = item.get("id").and_then(Value::as_str).map(String::from);
        let title: Arc<str> = item
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Busy")
            .into();
        let Some(start_obj) = item.get("start") else { continue };
        let Some(end_obj) = item.get("end") else { continue };

        let meeting_url: Option<Arc<str>> = item
            .get("hangoutLink")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                item.get("conferenceData")
                    .and_then(|c| c.get("entryPoints"))
                    .and_then(Value::as_array)
                    .and_then(|eps| {
                        eps.iter()
                            .find(|ep| ep.get("entryPointType").and_then(Value::as_str) == Some("video"))
                            .and_then(|ep| ep.get("uri").and_then(Value::as_str))
                            .map(str::to_string)
                    })
            })
            .or_else(|| {
                ["location", "description"]
                    .into_iter()
                    .filter_map(|k| item.get(k).and_then(Value::as_str))
                    .find_map(crate::calendar::ics::extract_meeting_url)
            })
            .map(Arc::from);

        if let (Some(sd), Some(ed)) = (start_obj.get("date").and_then(Value::as_str), end_obj.get("date").and_then(Value::as_str)) {
            if let (Some(s_min), Some(e_min)) = (date_str_to_min(sd), date_str_to_min(ed)) {
                if let Some(id) = google_id {
                    ids.insert((s_min, title.to_string()), id);
                }
                out.push(Event { title, start: s_min, end: e_min.max(s_min + DAY_MIN), all_day: true, meeting_url: meeting_url.clone() });
            }
        } else if let (Some(st), Some(et)) = (
            start_obj.get("dateTime").and_then(Value::as_str),
            end_obj.get("dateTime").and_then(Value::as_str),
        ) {
            if let (Some(s_min), Some(e_min)) = (rfc3339_to_local_min(st), rfc3339_to_local_min(et)) {
                if let Some(id) = google_id {
                    ids.insert((s_min, title.to_string()), id);
                }
                out.push(Event { title, start: s_min, end: e_min.max(s_min + 1), all_day: false, meeting_url });
            }
        }
    }
    out.sort_by(|a, b| (a.start, &a.title).cmp(&(b.start, &b.title)));
    (out, ids)
}

fn date_str_to_min(s: &str) -> Option<i64> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    let day = Day { year: d.year(), month: d.month() as u8, day: d.day() as u8 };
    Some(day.number() * DAY_MIN)
}

fn rfc3339_to_local_min(s: &str) -> Option<i64> {
    let dt = DateTime::parse_from_rfc3339(s).ok()?.with_timezone(&Local);
    let day = Day { year: dt.year(), month: dt.month() as u8, day: dt.day() as u8 };
    let naive = dt.naive_local();
    let midnight = Local.from_local_datetime(&naive.date().and_hms_opt(0, 0, 0)?).earliest()?;
    let mins = (dt - midnight).num_minutes();
    Some(day.number() * DAY_MIN + mins)
}

/// Parses `GET /callback?state=...&code=... HTTP/1.1` from the loopback socket.
pub fn parse_callback_request(req: &str) -> Option<(String, String)> {
    let first = req.lines().next()?;
    let path = first.split_whitespace().nth(1)?;
    let query = path.split_once('?')?.1;
    let mut code = None;
    let mut state = None;
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else { continue };
        match k {
            "code" => code = Some(percent_decode(v)),
            "state" => state = Some(percent_decode(v)),
            _ => {}
        }
    }
    Some((code?, state?))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                && let Ok(val) = u8::from_str_radix(hex, 16)
            {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Generates `N` cryptographically secure random bytes via Windows `BCryptGenRandom` and encodes as base64url.
fn random_b64url<const N: usize>() -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut seed = [0u8; N];
    let status = unsafe { BCryptGenRandom(None, &mut seed, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_err() {
        return Err(format!("CSPRNG failed: {status:?}"));
    }
    Ok(base64url(&seed))
}

/// Generates a 64-character URL-safe PKCE verifier using `BCryptGenRandom`.
fn generate_verifier() -> Result<String, String> {
    random_b64url::<48>()
}

/// Computes RFC 7636 PKCE `S256` challenge = `BASE64URL(SHA256(verifier))`.
pub fn pkce_challenge(verifier: &str) -> String {
    base64url(&sha256(verifier.as_bytes()))
}

/// Pure-Rust SHA-256 (FIPS 180-4) — avoids pulling in external crypto crates.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (dst, add) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *dst = dst.wrapping_add(add);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64url(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_s256_matches_rfc_7636_appendix_b() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(pkce_challenge(verifier), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn parses_google_desktop_client_json_and_callback_query() {
        let j = "\u{FEFF}{\"installed\":{\"client_id\":\"123.apps.googleusercontent.com\",\"client_secret\":\"sec-456\"}}";
        assert_eq!(parse_client_paste(j), Some(("123.apps.googleusercontent.com".into(), "sec-456".into())));
        let copied_ui = "ID do cliente\n999-abc.apps.googleusercontent.com\nChave secreta\nGOCSPX-secret123456";
        assert_eq!(
            parse_client_paste(copied_ui),
            Some(("999-abc.apps.googleusercontent.com".into(), "GOCSPX-secret123456".into()))
        );
        let req = "GET /callback?state=abc123&code=4%2F0AX4Xf HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(parse_callback_request(req), Some(("4/0AX4Xf".into(), "abc123".into())));
    }

    #[test]
    fn builds_valid_google_calendar_event_payloads() {
        let d = Day { year: 2026, month: 12, day: 18 }.number() * DAY_MIN;
        let timed: Value = serde_json::from_str(&build_event_json("Dentista", d + 14 * 60 + 30, d + 15 * 60 + 30, false).unwrap()).unwrap();
        assert_eq!(timed["summary"], "Dentista");
        assert!(timed["start"]["dateTime"].as_str().unwrap().contains("2026-12-18T14:30:00"));
        let all_day: Value = serde_json::from_str(&build_event_json("Férias", d, d + DAY_MIN, true).unwrap()).unwrap();
        assert_eq!(all_day["start"]["date"], "2026-12-18");
        assert_eq!(all_day["end"]["date"], "2026-12-19");
    }

    #[test]
    fn parses_google_calendar_all_day_and_timed_events() {
        let v = serde_json::json!({
            "items": [
                { "summary": "Feriado", "start": { "date": "2026-12-25" }, "end": { "date": "2026-12-26" } },
                { "summary": "Daily", "start": { "dateTime": "2026-12-17T14:00:00-03:00" }, "end": { "dateTime": "2026-12-17T14:30:00-03:00" } },
                { "summary": "Gone", "status": "cancelled", "start": { "date": "2026-12-20" }, "end": { "date": "2026-12-21" } }
            ]
        });
        let evs = parse_google_events(&v);
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].title.as_ref(), "Daily");
        assert!(!evs[0].all_day);
        assert_eq!(evs[1].title.as_ref(), "Feriado");
        assert!(evs[1].all_day);
    }

    #[test]
    fn percent_decode_handles_non_ascii_after_percent_without_panic() {
        assert_eq!(percent_decode("%é"), "%é");
        assert_eq!(percent_decode("%🔥"), "%🔥");
    }
}
