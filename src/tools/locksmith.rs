//! Native File Locksmith powered by Windows Restart Manager (`RmStartSession` / `RmGetList`).
//! Runs on a short-lived worker thread; 0% CPU idle, zero extra crates.

use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
};
use windows::core::{PCWSTR, PWSTR};

use crate::events::{AppEvent, EventSender};
use crate::net;
use crate::tools::News;

const MAX_DIR_FILES: usize = 32;

/// One running process holding a lock on the queried file(s).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockingProcess {
    pub pid: u32,
    pub name: String,
}

struct RmSession(u32);

impl Drop for RmSession {
    fn drop(&mut self) {
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

fn wide_null(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

fn decode_utf16_nul(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// Finds running processes holding handles/locks on `path` (or up to 32 files inside it if a folder).
pub fn find_locking_processes(path: &Path) -> Result<Vec<LockingProcess>, String> {
    if !path.exists() {
        return Err("Arquivo ou pasta não encontrado.".into());
    }

    let targets: Vec<PathBuf> = if path.is_file() {
        vec![path.to_path_buf()]
    } else if path.is_dir() {
        let mut files = Vec::new();
        if let Ok(rd) = std::fs::read_dir(path) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_file() {
                    files.push(p);
                    if files.len() >= MAX_DIR_FILES {
                        break;
                    }
                }
            }
        }
        if files.is_empty() {
            return Ok(Vec::new());
        }
        files
    } else {
        return Ok(Vec::new());
    };

    let mut handle: u32 = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let rc = unsafe { RmStartSession(&mut handle, Some(0), PWSTR(key.as_mut_ptr())) };
    if rc != ERROR_SUCCESS {
        return Err(format!("Restart Manager indisponível ({rc:?})."));
    }
    let _guard = RmSession(handle);

    let wide_paths: Vec<Vec<u16>> = targets.iter().map(|p| wide_null(p)).collect();
    let ptrs: Vec<PCWSTR> = wide_paths.iter().map(|w| PCWSTR(w.as_ptr())).collect();
    let rc = unsafe { RmRegisterResources(handle, Some(&ptrs), None, None) };
    if rc != ERROR_SUCCESS {
        return Err(format!("Falha ao registrar arquivo ({rc:?})."));
    }

    let mut needed: u32 = 0;
    let mut count: u32 = 0;
    let mut reason: u32 = 0;
    let rc = unsafe { RmGetList(handle, &mut needed, &mut count, None, &mut reason) };
    if rc == ERROR_SUCCESS || needed == 0 {
        return Ok(Vec::new());
    }
    if rc != ERROR_MORE_DATA {
        return Err(format!("Falha ao consultar bloqueios ({rc:?})."));
    }

    let mut list = vec![RM_PROCESS_INFO::default(); needed as usize];
    count = needed;
    let mut rc = unsafe { RmGetList(handle, &mut needed, &mut count, Some(list.as_mut_ptr()), &mut reason) };
    if rc == ERROR_MORE_DATA && needed > 0 {
        list.resize(needed as usize, RM_PROCESS_INFO::default());
        count = needed;
        rc = unsafe { RmGetList(handle, &mut needed, &mut count, Some(list.as_mut_ptr()), &mut reason) };
    }
    if rc != ERROR_SUCCESS {
        return Err(format!("Falha ao listar processos ({rc:?})."));
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for info in list.into_iter().take(count as usize) {
        let pid = info.Process.dwProcessId;
        if pid == 0 || !seen.insert(pid) {
            continue;
        }
        let decoded = decode_utf16_nul(&info.strAppName);
        let name = if decoded.is_empty() { format!("PID {pid}") } else { decoded };
        out.push(LockingProcess { pid, name });
    }
    Ok(out)
}

/// Builds a concise `(title, detail)` pair for the File Locksmith toast notification.
pub fn format_lock_summary(file_name: &str, procs: &[LockingProcess]) -> (String, String) {
    if procs.is_empty() {
        return (
            "Arquivo livre".into(),
            format!("{file_name} não está travado por nenhum processo."),
        );
    }
    let title = format!("Travado por {} processo(s)", procs.len());
    let mut parts: Vec<String> = procs
        .iter()
        .take(3)
        .map(|p| format!("{} (PID {})", p.name, p.pid))
        .collect();
    if procs.len() > 3 {
        parts.push(format!("+{}", procs.len() - 3));
    }
    (title, parts.join(", "))
}

/// Queries locking processes asynchronously and sends `AppEvent::Tool(News::FileLocks { .. })`.
pub fn check_async(path: PathBuf, tx: EventSender) {
    net::spawn("locksmith", move || {
        let result = find_locking_processes(&path);
        tx.send(AppEvent::Tool(News::FileLocks { path, result }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_lock_summary_handles_zero_one_and_many() {
        let (t0, d0) = format_lock_summary("doc.pdf", &[]);
        assert_eq!(t0, "Arquivo livre");
        assert!(d0.contains("doc.pdf"));

        let one = vec![LockingProcess { pid: 42, name: "Word".into() }];
        let (t1, d1) = format_lock_summary("doc.pdf", &one);
        assert_eq!(t1, "Travado por 1 processo(s)");
        assert_eq!(d1, "Word (PID 42)");

        let many: Vec<LockingProcess> = (1..=5)
            .map(|i| LockingProcess { pid: i * 10, name: format!("App{i}") })
            .collect();
        let (tm, dm) = format_lock_summary("doc.pdf", &many);
        assert_eq!(tm, "Travado por 5 processo(s)");
        assert!(dm.contains("App1 (PID 10)") && dm.contains("App3 (PID 30)") && dm.contains("+2"));
    }

    #[test]
    fn missing_file_returns_error() {
        let fake = std::env::temp_dir().join("aurari-does-not-exist-locksmith-99999.txt");
        assert!(find_locking_processes(&fake).is_err());
    }
}
