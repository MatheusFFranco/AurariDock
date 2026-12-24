//! Dual-mode Gmail integration (zero server, zero paid Google CASA audit):
//! - Mode 1 (zero setup): reads live Gmail/Mail notifications from Windows.
//! - Mode 2 (real-time): read-only IMAP over native Windows TLS (`imap.gmail.com:993`)
//!   using a Google App Password sealed locally with Windows DPAPI.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Networking::HostName;
use windows::Networking::Sockets::{SocketProtectionLevel, StreamSocket};
use windows::Storage::Streams::{DataReader, DataWriter, InputStreamOptions, UnicodeEncoding};
use windows::core::HSTRING;

use crate::clipboard::secret;
use crate::config::data_dir;
use crate::events::{AppEvent, EventSender};
use crate::notifications::store::NotifItem;
use crate::{kept, log, net};

const IMAP_HOST: &str = "imap.gmail.com";
const IMAP_PORT: &str = "993";
const POLL_EVERY: Duration = Duration::from_secs(3 * 60);

/// One unread email summary displayed in the Gmail popover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailSummary {
    pub from: String,
    pub subject: String,
}

/// Live Gmail state mirrored to Smart Dock's Gmail widget & popover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GmailState {
    pub configured_imap: bool,
    pub unread: usize,
    pub messages: Vec<MailSummary>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct StoredImap {
    email: String,
    /// Google App Password sealed with Windows DPAPI.
    app_password: String,
}

static CRED: Mutex<Option<StoredImap>> = Mutex::new(None);
static PAUSED: AtomicBool = AtomicBool::new(false);
static WAKE: OnceLock<Mutex<std::sync::mpsc::Sender<()>>> = OnceLock::new();
static TX: OnceLock<EventSender> = OnceLock::new();

fn file_path() -> PathBuf {
    data_dir().join("gmail.json")
}

fn load_cred() -> StoredImap {
    let mut g = CRED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = g.as_ref() {
        return c.clone();
    }
    let loaded: StoredImap = kept::load(&file_path());
    *g = Some(loaded.clone());
    loaded
}

pub fn is_imap_configured() -> bool {
    let c = load_cred();
    !c.email.is_empty() && !c.app_password.is_empty()
}

pub fn configured_email() -> Option<String> {
    let c = load_cred();
    (!c.email.is_empty() && !c.app_password.is_empty()).then_some(c.email)
}

/// Parses a clipboard paste containing `"email@gmail.com xxxx xxxx xxxx xxxx"` or two lines (`email\napp_password`).
pub fn parse_imap_paste(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut tokens = trimmed.split_whitespace();
    let email = tokens.next()?.trim();
    if !email.contains('@') || !email.contains('.') {
        return None;
    }
    let pass: String = tokens.collect::<Vec<&str>>().join("");
    if pass.len() < 8 {
        return None;
    }
    Some((email.to_string(), pass))
}

/// Saves Gmail email + DPAPI-sealed Google App Password and triggers an immediate IMAP check.
pub fn save_imap_from_paste(text: &str) -> Result<String, String> {
    let Some((email, pass)) = parse_imap_paste(text) else {
        return Err("Copy: email@gmail.com app_password".into());
    };
    let sealed = secret::seal(&pass).ok_or_else(|| "Windows DPAPI refused to seal password".to_string())?;
    let stored = StoredImap { email: email.clone(), app_password: sealed };
    kept::save(&file_path(), &stored).map_err(|e| e.to_string())?;
    *CRED.lock().unwrap_or_else(|e| e.into_inner()) = Some(stored);
    sync_now();
    Ok(email)
}

/// Removes stored Gmail IMAP credentials and reverts to Windows Notifications mode.
pub fn disconnect(tx: &EventSender) {
    let empty = StoredImap::default();
    let _ = kept::save(&file_path(), &empty);
    *CRED.lock().unwrap_or_else(|e| e.into_inner()) = Some(empty);
    tx.send(AppEvent::Gmail(GmailState::default()));
}

/// Removes stored Gmail IMAP credentials using the global sender (for Settings UI).
pub fn disconnect_default() {
    if let Some(tx) = TX.get() {
        disconnect(tx);
    } else {
        let empty = StoredImap::default();
        let _ = kept::save(&file_path(), &empty);
        *CRED.lock().unwrap_or_else(|e| e.into_inner()) = Some(empty);
    }
}

pub fn set_paused(paused: bool) {
    PAUSED.store(paused, Ordering::Relaxed);
}

pub fn sync_now() {
    if let Some(w) = WAKE.get() {
        let _ = w.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }
}

/// Starts the background Gmail IMAP poller once (parks at 0% CPU when unconfigured or in games).
pub fn start(tx: EventSender) {
    let _ = TX.set(tx.clone());
    if WAKE.get().is_some() {
        return;
    }
    let (wtx, wrx) = std::sync::mpsc::channel();
    if WAKE.set(Mutex::new(wtx)).is_err() {
        return;
    }
    net::spawn("gmail-imap", move || {
        let mut last: Option<Instant> = None;
        loop {
            let active = is_imap_configured() && !PAUSED.load(Ordering::Relaxed);
            if active && last.is_none_or(|t| t.elapsed() >= POLL_EVERY) {
                let st = fetch_imap();
                tx.send(AppEvent::Gmail(st));
                last = Some(Instant::now());
            }
            match wrx.recv_timeout(Duration::from_secs(30)) {
                Ok(()) => last = None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

/// Mode 1 (zero setup): builds Gmail summary from Windows' live notification center.
pub fn from_notifications(items: &[NotifItem]) -> GmailState {
    let mut msgs = Vec::new();
    for it in items {
        let app = it.app.to_ascii_lowercase();
        let aumid = it.aumid.to_ascii_lowercase();
        let body = it.body.to_ascii_lowercase();
        let is_gmail = app.contains("gmail")
            || aumid.contains("mail.google")
            || aumid.contains("gmail")
            || body.contains("mail.google.com");
        if is_gmail {
            msgs.push(MailSummary {
                from: if it.title.is_empty() { it.app.clone() } else { it.title.clone() },
                subject: it.body.clone(),
            });
        }
    }
    GmailState {
        configured_imap: false,
        unread: msgs.len(),
        messages: msgs.into_iter().take(5).collect(),
        last_error: None,
    }
}

fn fetch_imap() -> GmailState {
    let cred = load_cred();
    let Some(pass) = secret::unseal(&cred.app_password) else {
        return GmailState {
            configured_imap: true,
            unread: 0,
            messages: Vec::new(),
            last_error: Some("DPAPI unseal failed".into()),
        };
    };
    match imap_check(&cred.email, &pass) {
        Ok((unread, messages)) => GmailState {
            configured_imap: true,
            unread,
            messages,
            last_error: None,
        },
        Err(e) => {
            log::debug(&format!("gmail imap failed: {e}"));
            GmailState {
                configured_imap: true,
                unread: 0,
                messages: Vec::new(),
                last_error: Some(e),
            }
        }
    }
}

struct ImapConn {
    _socket: StreamSocket,
    reader: DataReader,
    writer: DataWriter,
    buf: String,
}

impl ImapConn {
    fn connect() -> Result<Self, String> {
        let socket = StreamSocket::new().map_err(|e| e.to_string())?;
        let host = HostName::CreateHostName(&HSTRING::from(IMAP_HOST)).map_err(|e| e.to_string())?;
        socket
            .ConnectWithProtectionLevelAsync(&host, &HSTRING::from(IMAP_PORT), SocketProtectionLevel::Tls12)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|e| e.to_string())?;
        let reader = DataReader::CreateDataReader(&socket.InputStream().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        reader.SetInputStreamOptions(InputStreamOptions::Partial).map_err(|e| e.to_string())?;
        reader.SetUnicodeEncoding(UnicodeEncoding::Utf8).map_err(|e| e.to_string())?;
        let writer = DataWriter::CreateDataWriter(&socket.OutputStream().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let mut conn = Self { _socket: socket, reader, writer, buf: String::new() };
        // Read server greeting (* OK ...)
        let _ = conn.read_line()?;
        Ok(conn)
    }

    fn read_line(&mut self) -> Result<String, String> {
        loop {
            if let Some(pos) = self.buf.find('\n') {
                let line = self.buf[..=pos].to_string();
                self.buf.drain(..=pos);
                return Ok(line);
            }
            let n = self.reader.LoadAsync(4096).map_err(|e| e.to_string())?.join().map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("IMAP connection closed".into());
            }
            let mut bytes = vec![0u8; n as usize];
            self.reader.ReadBytes(&mut bytes).map_err(|e| e.to_string())?;
            self.buf.push_str(&String::from_utf8_lossy(&bytes));
            if self.buf.len() > 256 * 1024 {
                return Err("IMAP response too large".into());
            }
        }
    }

    fn command(&mut self, tag: &str, cmd: &str) -> Result<Vec<String>, String> {
        let wire = format!("{tag} {cmd}\r\n");
        self.writer.WriteBytes(wire.as_bytes()).map_err(|e| e.to_string())?;
        self.writer.StoreAsync().map_err(|e| e.to_string())?.join().map_err(|e| e.to_string())?;
        let ok_prefix = format!("{tag} OK");
        let no_prefix = format!("{tag} NO");
        let bad_prefix = format!("{tag} BAD");
        let mut lines = Vec::new();
        for _ in 0..400 {
            let line = self.read_line()?;
            if line.starts_with(&ok_prefix) {
                return Ok(lines);
            }
            if line.starts_with(&no_prefix) || line.starts_with(&bad_prefix) {
                return Err(line.trim().to_string());
            }
            lines.push(line);
        }
        Err("IMAP command did not terminate".into())
    }
}

fn quote_imap(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if c == '\\' || c == '"' {
            out.push('\\');
        }
        if c != '\r' && c != '\n' {
            out.push(c);
        }
    }
    out.push('"');
    out
}

fn imap_check(email: &str, app_password: &str) -> Result<(usize, Vec<MailSummary>), String> {
    let mut c = ImapConn::connect()?;
    c.command("A1", &format!("LOGIN {} {}", quote_imap(email), quote_imap(app_password)))?;
    let status = c.command("A2", "STATUS INBOX (UNSEEN)")?;
    let unread = parse_unseen_count(&status);
    let mut messages = Vec::new();
    if unread > 0 {
        let _ = c.command("A3", "EXAMINE INBOX");
        if let Ok(search) = c.command("A4", "SEARCH UNSEEN") {
            let ids = parse_search_ids(&search);
            let latest: Vec<u32> = ids.into_iter().rev().take(5).collect();
            if !latest.is_empty() {
                let seq = latest.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
                if let Ok(fetched) = c.command("A5", &format!("FETCH {seq} (BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])")) {
                    messages = parse_fetched_headers(&fetched);
                    messages.reverse();
                }
            }
        }
    }
    let _ = c.command("A6", "LOGOUT");
    Ok((unread, messages))
}

/// Parses `* STATUS "INBOX" (UNSEEN 4)` -> `4`.
pub fn parse_unseen_count(lines: &[String]) -> usize {
    for l in lines {
        let upper = l.to_ascii_uppercase();
        if let Some(pos) = upper.find("UNSEEN") {
            let rest = l[pos + 6..].trim_start();
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<usize>() {
                return n;
            }
        }
    }
    0
}

/// Parses `* SEARCH 101 104 109` -> `[101, 104, 109]`.
pub fn parse_search_ids(lines: &[String]) -> Vec<u32> {
    let mut ids = Vec::new();
    for l in lines {
        if let Some(rest) = l.trim_start().strip_prefix("* SEARCH") {
            for tok in rest.split_whitespace() {
                if let Ok(id) = tok.parse::<u32>() {
                    ids.push(id);
                }
            }
        }
    }
    ids
}

/// Parses `From:` and `Subject:` headers out of IMAP `FETCH` response lines.
pub fn parse_fetched_headers(lines: &[String]) -> Vec<MailSummary> {
    let mut out = Vec::new();
    let mut cur = MailSummary::default();
    let mut in_msg = false;
    for raw in lines {
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.starts_with("* ") && line.contains("FETCH") {
            if in_msg && (!cur.from.is_empty() || !cur.subject.is_empty()) {
                out.push(std::mem::take(&mut cur));
            }
            in_msg = true;
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("from:").map(|_| line[5..].trim()) {
            cur.from = clean_sender(&decode_rfc2047(v));
        } else if let Some(v) = lower.strip_prefix("subject:").map(|_| line[8..].trim()) {
            cur.subject = decode_rfc2047(v);
        }
    }
    if in_msg && (!cur.from.is_empty() || !cur.subject.is_empty()) {
        out.push(cur);
    }
    out
}

fn clean_sender(raw: &str) -> String {
    let s = raw.trim().trim_matches('"');
    if let Some((name, _)) = s.split_once('<') {
        let n = name.trim().trim_matches('"');
        if !n.is_empty() {
            return n.to_string();
        }
    }
    s.trim_matches(['<', '>']).to_string()
}

/// Decodes common `=?UTF-8?B?...?=` and `=?UTF-8?Q?...?=` email headers softly.
pub fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("?=") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let token = &after[..end];
        let mut parts = token.splitn(3, '?');
        let (_charset, enc, payload) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        match enc.to_ascii_uppercase().as_str() {
            "B" => out.push_str(&String::from_utf8_lossy(&b64_decode(payload))),
            "Q" => out.push_str(&q_decode(payload)),
            _ => out.push_str(payload),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn q_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'_' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'=' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                && let Ok(v) = u8::from_str_radix(hex, 16)
            {
                out.push(v);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u8;
    for b in s.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_imap_credentials_and_status_counts() {
        assert_eq!(
            parse_imap_paste("user@gmail.com abcd efgh ijkl mnop"),
            Some(("user@gmail.com".into(), "abcdefghijklmnop".into()))
        );
        assert_eq!(parse_imap_paste("not-an-email 1234"), None);
        assert_eq!(parse_unseen_count(&["* STATUS \"INBOX\" (UNSEEN 7)\r\n".into()]), 7);
        assert_eq!(parse_search_ids(&["* SEARCH 12 19 42\r\n".into()]), vec![12, 19, 42]);
    }

    #[test]
    fn parses_fetch_headers_and_decodes_utf8_rfc2047() {
        let lines: Vec<String> = vec![
            "* 12 FETCH (BODY[HEADER.FIELDS (FROM SUBJECT)] {64}\r\n".into(),
            "From: \"GitHub\" <noreply@github.com>\r\n".into(),
            "Subject: =?UTF-8?Q?Ol=C3=A1_Mundo?=\r\n".into(),
            ")\r\n".into(),
        ];
        let msgs = parse_fetched_headers(&lines);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].from, "GitHub");
        assert_eq!(msgs[0].subject, "Olá Mundo");
    }

    #[test]
    fn q_decode_handles_non_ascii_after_equals_without_panic() {
        assert_eq!(q_decode("=é"), "=é");
        assert_eq!(q_decode("=🔥"), "=🔥");
    }
}
