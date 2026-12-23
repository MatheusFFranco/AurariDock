//! On-demand user-mode telemetry and quick actions for Smart Dock widgets.
//!
//! Runs on a single parked background worker thread so the UI thread never
//! blocks on NVML, process snapshots, WMI/DDC-CI brightness, disk queries,
//! or Recycle Bin enumeration. When `paused` is true (fullscreen games) or
//! no active widget needs telemetry (`mask == 0`), the worker parks at 0% CPU.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO, SHQueryRecycleBinW,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_SHOWNORMAL, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::controls::display::Display;
use crate::controls::registry::{read_number, write_number};
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::taskmgr::calc::{ProcId, group, top_n};
use crate::taskmgr::sys::{Nvml, ProcReader, memory, net_octets_each_way, system_cpu, system_times};

/// Bitmask describing which telemetry probes are needed by the active Smart Dock slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServiceMask(pub u32);

impl ServiceMask {
    pub const NONE: ServiceMask = ServiceMask(0);
    pub const GPU_TEMP: ServiceMask = ServiceMask(1 << 0);
    pub const CPU: ServiceMask = ServiceMask(1 << 1);
    pub const RAM: ServiceMask = ServiceMask(1 << 2);
    pub const STORAGE: ServiceMask = ServiceMask(1 << 3);
    pub const RECYCLE: ServiceMask = ServiceMask(1 << 4);
    pub const TOP_PROCS: ServiceMask = ServiceMask(1 << 5);
    pub const NETWORK: ServiceMask = ServiceMask(1 << 6);
    pub const BRIGHTNESS: ServiceMask = ServiceMask(1 << 7);
    pub const RECENT: ServiceMask = ServiceMask(1 << 8);
    pub const SYSTEM_FLAGS: ServiceMask = ServiceMask(1 << 9);
    pub const POWER_PLAN: ServiceMask = ServiceMask(1 << 10);
    pub const BT_BATTERY: ServiceMask = ServiceMask(1 << 11);
    pub const PING: ServiceMask = ServiceMask(1 << 12);

    pub const fn or(self, other: ServiceMask) -> ServiceMask {
        ServiceMask(self.0 | other.0)
    }

    pub const fn has(self, flag: ServiceMask) -> bool {
        (self.0 & flag.0) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Usage snapshot for one local fixed drive (e.g. `C:`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskStat {
    /// Drive root prefix without backslash, e.g. `"C:"`.
    pub letter: String,
    /// Optional volume label, e.g. `"Games"`.
    pub label: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub pct: u8,
}

/// Compact media state mirrored from `AppEvent::Media` (zero duplicate GSMTC polling).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaBrief {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
}

/// Summary of one running app for Top CPU / Top RAM widgets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcBrief {
    pub name: String,
    pub pid: u32,
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    pub protected: bool,
}

/// Recently opened file shortcut from Windows' Recent folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentFile {
    pub name: String,
    pub path: String,
}

/// Active Windows power plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerPlanKind {
    PowerSaver,
    #[default]
    Balanced,
    HighPerformance,
    Custom,
}

/// Connected Bluetooth device battery reading for the BT Battery widget.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BtBatteryStat {
    pub name: String,
    pub address: String,
    pub connected: bool,
    pub battery: Option<u8>,
}

/// Snapshot of Smart Dock system metrics collected off the UI thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DockTelemetry {
    /// NVIDIA GPU core temperature in Celsius via user-mode `nvml.dll`.
    pub gpu_temp_c: Option<u32>,
    /// Machine-wide CPU utilization (0..=100).
    pub cpu_pct: u8,
    /// Physical memory utilization (0..=100).
    pub ram_pct: u8,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub disks: Vec<DiskStat>,
    pub recycle_items: u64,
    pub recycle_bytes: u64,
    /// Top 5 apps by CPU and RAM (only populated when `TOP_PROCS` is active).
    pub top_cpu: Vec<ProcBrief>,
    pub top_ram: Vec<ProcBrief>,
    /// Live network throughput in bytes/sec + normalized sparkline samples (0..=1).
    pub net_down_bps: f64,
    pub net_up_bps: f64,
    pub net_history: Vec<f32>,
    /// Active monitor brightness (0..=100), when supported by WMI / DDC-CI.
    pub brightness_pct: Option<u8>,
    pub brightness_screens: usize,
    /// Latest Windows Recent files.
    pub recent_files: Vec<RecentFile>,
    /// Windows dark app theme (`AppsUseLightTheme == 0`).
    pub dark_mode: bool,
    /// Windows Do Not Disturb / quiet notifications flag.
    pub dnd: bool,
    /// Active Windows power plan.
    pub power_plan: PowerPlanKind,
    /// Connected Bluetooth devices + battery levels (only populated when `BT_BATTERY` is active).
    pub bt_devices: Vec<BtBatteryStat>,
    /// Latest TCP ping latency in ms + normalized sparkline history (only when `PING` is active).
    pub ping_ms: Option<u32>,
    pub ping_history: Vec<f32>,
}

/// Polling interval while active and not paused in a fullscreen game.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(3);

/// Storage, Recycle Bin, Recent and Flags change slowly: refresh every Nth tick (or on demand).
const SLOW_DIVIDER: u32 = 4;

/// Maximum sparkline history samples for the Network widget.
pub const NET_SPARK_CAP: usize = 14;

/// Worker commands sent from UI clicks without blocking the UI thread.
enum WorkerCmd {
    SetBrightness(f32),
    SwitchBrightnessScreen,
}

struct Shared {
    mask: AtomicU32,
    paused: AtomicBool,
    stop: AtomicBool,
    force: AtomicBool,
    cmds: Mutex<Vec<WorkerCmd>>,
    wake_lock: Mutex<()>,
    wake_cv: Condvar,
}

/// Cloneable trigger to wake the telemetry worker after an action (e.g. Empty Recycle Bin).
#[derive(Clone)]
pub struct RefreshHandle {
    shared: Arc<Shared>,
}

impl RefreshHandle {
    pub fn trigger(&self) {
        self.shared.force.store(true, Ordering::Relaxed);
        let _g = self.shared.wake_lock.lock();
        self.shared.wake_cv.notify_all();
    }
}

/// Background telemetry worker owned by `taskbar::Host`.
pub struct TelemetryWorker {
    shared: Arc<Shared>,
}

impl TelemetryWorker {
    pub fn refresh_handle(&self) -> RefreshHandle {
        RefreshHandle { shared: Arc::clone(&self.shared) }
    }

    pub fn start(tx: EventSender, mask: ServiceMask, paused: bool) -> Self {
        let shared = Arc::new(Shared {
            mask: AtomicU32::new(mask.0),
            paused: AtomicBool::new(paused),
            stop: AtomicBool::new(false),
            force: AtomicBool::new(true),
            cmds: Mutex::new(Vec::new()),
            wake_lock: Mutex::new(()),
            wake_cv: Condvar::new(),
        });
        let s = Arc::clone(&shared);
        let res = std::thread::Builder::new().name("dock-metrics".into()).spawn(move || run_worker(s, tx));
        if let Err(e) = res {
            log::debug(&format!("taskbar metrics thread failed: {e}"));
        }
        TelemetryWorker { shared }
    }

    pub fn set_mask(&self, mask: ServiceMask) {
        let prev = self.shared.mask.swap(mask.0, Ordering::Relaxed);
        if prev != mask.0 {
            self.shared.force.store(true, Ordering::Relaxed);
            self.wake();
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let prev = self.shared.paused.swap(paused, Ordering::Relaxed);
        if prev != paused {
            if !paused {
                self.shared.force.store(true, Ordering::Relaxed);
            }
            self.wake();
        }
    }

    /// Sets monitor brightness off the UI thread (WMI / DDC-CI).
    pub fn set_brightness(&self, v: f32) {
        if let Ok(mut q) = self.shared.cmds.lock() {
            q.push(WorkerCmd::SetBrightness(v.clamp(0.0, 1.0)));
        }
        self.refresh_now();
    }

    /// Switches which monitor the brightness slider controls (Built-In / External).
    pub fn switch_brightness_screen(&self) {
        if let Ok(mut q) = self.shared.cmds.lock() {
            q.push(WorkerCmd::SwitchBrightnessScreen);
        }
        self.refresh_now();
    }

    /// Requests an immediate refresh (e.g., after emptying the Recycle Bin or opening a popover).
    pub fn refresh_now(&self) {
        self.shared.force.store(true, Ordering::Relaxed);
        self.wake();
    }

    fn wake(&self) {
        let _g = self.shared.wake_lock.lock();
        self.shared.wake_cv.notify_all();
    }
}

impl Drop for TelemetryWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.wake();
    }
}

fn logical_cpus() -> u32 {
    let mut info = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut info) };
    info.dwNumberOfProcessors.max(1)
}

fn run_worker(shared: Arc<Shared>, tx: EventSender) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let cpus = logical_cpus();
    let mut nvml: Option<Nvml> = None;
    let mut nvml_tried = false;
    let mut display: Option<Display> = None;
    let mut proc_reader = ProcReader::default();
    let mut prev_procs: HashMap<ProcId, u64> = HashMap::new();
    let mut prev_proc_at = Instant::now();
    let mut prev_cpu = system_times();
    let mut prev_net: Option<((u64, u64), Instant)> = None;
    let mut net_raw: Vec<f64> = Vec::with_capacity(NET_SPARK_CAP);

    let mut cached_disks: Vec<DiskStat> = Vec::new();
    let mut cached_recycle: (u64, u64) = (0, 0);
    let mut cached_recent: Vec<RecentFile> = Vec::new();
    let mut cached_dark = read_dark_mode();
    let mut cached_dnd = read_dnd();
    let mut cached_brightness: Option<u8> = None;
    let mut cached_screens: usize = 0;
    let mut cached_power_plan = active_power_plan();
    let mut cached_bt: Vec<BtBatteryStat> = Vec::new();
    let mut cached_ping;
    let mut ping_history: Vec<f32> = Vec::with_capacity(NET_SPARK_CAP);
    let mut tick: u32 = 0;

    loop {
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }

        // Drain any pending brightness commands even if mask just updated.
        let cmds: Vec<WorkerCmd> = shared.cmds.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        if !cmds.is_empty() {
            let d = display.get_or_insert_with(Display::new);
            for cmd in cmds {
                match cmd {
                    WorkerCmd::SetBrightness(v) => {
                        let _ = d.set_brightness(v);
                        cached_brightness = Some((v * 100.0).round().clamp(0.0, 100.0) as u8);
                    }
                    WorkerCmd::SwitchBrightnessScreen => {
                        d.switch_screen();
                        cached_brightness = d.brightness().map(|v| (v * 100.0).round().clamp(0.0, 100.0) as u8);
                    }
                }
            }
            cached_screens = d.screens().len();
        }

        let mask = ServiceMask(shared.mask.load(Ordering::Relaxed));
        let paused = shared.paused.load(Ordering::Relaxed);

        // Automatically unload nvml.dll (~27 MB private RAM) whenever GPU Temp is disabled.
        if !mask.has(ServiceMask::GPU_TEMP) && nvml.is_some() {
            nvml = None;
            nvml_tried = false;
        }
        if !mask.has(ServiceMask::BRIGHTNESS) && display.is_some() {
            display = None;
        }

        if paused || mask.is_empty() {
            let guard = shared.wake_lock.lock().unwrap_or_else(|e| e.into_inner());
            if !shared.stop.load(Ordering::Relaxed)
                && (shared.paused.load(Ordering::Relaxed) || shared.mask.load(Ordering::Relaxed) == 0)
            {
                drop(shared.wake_cv.wait(guard));
            }
            prev_cpu = system_times();
            prev_net = None;
            prev_procs.clear();
            continue;
        }

        let forced = shared.force.swap(false, Ordering::Relaxed);
        let run_slow = forced || tick % SLOW_DIVIDER == 0;
        tick = tick.wrapping_add(1);

        let gpu_temp_c = if mask.has(ServiceMask::GPU_TEMP) {
            if !nvml_tried {
                nvml = Nvml::load();
                nvml_tried = true;
            }
            nvml.as_ref().and_then(Nvml::temperature)
        } else {
            None
        };

        let cpu_pct = if mask.has(ServiceMask::CPU) {
            let now = system_times();
            let pct = match (prev_cpu, now) {
                (Some(a), Some(b)) => system_cpu(a, b).round().clamp(0.0, 100.0) as u8,
                _ => 0,
            };
            prev_cpu = now;
            pct
        } else {
            0
        };

        let (ram_used_bytes, ram_total_bytes, ram_pct) = if mask.has(ServiceMask::RAM) {
            let (used, total) = memory();
            (used, total, percent_u8(used, total))
        } else {
            (0, 0, 0)
        };

        let (top_cpu, top_ram) = if mask.has(ServiceMask::TOP_PROCS) {
            let raw = proc_reader.read();
            let now = Instant::now();
            let elapsed_100ns = (now.duration_since(prev_proc_at).as_nanos() / 100) as u64;
            let grouped = group(&prev_procs, &raw, elapsed_100ns.max(1), cpus);
            prev_procs = raw.iter().map(|p| (p.id, p.cpu_100ns)).collect();
            prev_proc_at = now;
            let to_brief = |rows: Vec<crate::taskmgr::calc::AppRow>| -> Vec<ProcBrief> {
                rows.into_iter()
                    .map(|r| ProcBrief {
                        name: r.display,
                        pid: r.procs.first().map_or(0, |id| id.pid),
                        cpu_pct: r.cpu,
                        mem_bytes: r.mem,
                        protected: r.protected,
                    })
                    .collect()
            };
            let tc = to_brief(top_n(grouped.clone(), crate::config::SortBy::Cpu, 5));
            let tr = to_brief(top_n(grouped, crate::config::SortBy::Memory, 5));
            (tc, tr)
        } else {
            prev_procs.clear();
            (Vec::new(), Vec::new())
        };

        let (net_down_bps, net_up_bps, net_history) = if mask.has(ServiceMask::NETWORK) {
            let now_oct = net_octets_each_way();
            let now_t = Instant::now();
            let (down, up) = match prev_net {
                Some((before, at)) => {
                    let secs = now_t.duration_since(at).as_secs_f64();
                    (super::net::per_second(before.0, now_oct.0, secs), super::net::per_second(before.1, now_oct.1, secs))
                }
                None => (0.0, 0.0),
            };
            prev_net = Some((now_oct, now_t));
            net_raw.push(down + up);
            if net_raw.len() > NET_SPARK_CAP {
                net_raw.remove(0);
            }
            let peak = net_raw.iter().copied().fold(10_000.0f64, f64::max);
            let hist: Vec<f32> = net_raw.iter().map(|&v| (v / peak).clamp(0.0, 1.0) as f32).collect();
            (down, up, hist)
        } else {
            prev_net = None;
            net_raw.clear();
            (0.0, 0.0, Vec::new())
        };

        if run_slow {
            if mask.has(ServiceMask::STORAGE) {
                cached_disks = read_disks();
            }
            if mask.has(ServiceMask::RECYCLE) {
                cached_recycle = query_recycle_bin();
            }
            if mask.has(ServiceMask::RECENT) {
                cached_recent = read_recent_files(8);
            }
            if mask.has(ServiceMask::SYSTEM_FLAGS) {
                cached_dark = read_dark_mode();
                cached_dnd = read_dnd();
            }
            if mask.has(ServiceMask::BRIGHTNESS) {
                let d = display.get_or_insert_with(Display::new);
                d.follow_monitors();
                cached_screens = d.screens().len();
                cached_brightness = d.brightness().map(|v| (v * 100.0).round().clamp(0.0, 100.0) as u8);
            }
            if mask.has(ServiceMask::POWER_PLAN) {
                cached_power_plan = active_power_plan();
            }
            if mask.has(ServiceMask::BT_BATTERY) {
                cached_bt = read_bt_batteries();
            }
        }

        if mask.has(ServiceMask::PING) {
            cached_ping = measure_ping_ms();
            if let Some(ms) = cached_ping {
                if ping_history.len() >= NET_SPARK_CAP {
                    ping_history.remove(0);
                }
                ping_history.push((ms as f32 / 150.0).clamp(0.05, 1.0));
            }
        } else {
            cached_ping = None;
            ping_history.clear();
        }

        let snapshot = DockTelemetry {
            gpu_temp_c,
            cpu_pct,
            ram_pct,
            ram_used_bytes,
            ram_total_bytes,
            disks: if mask.has(ServiceMask::STORAGE) { cached_disks.clone() } else { Vec::new() },
            recycle_items: if mask.has(ServiceMask::RECYCLE) { cached_recycle.0 } else { 0 },
            recycle_bytes: if mask.has(ServiceMask::RECYCLE) { cached_recycle.1 } else { 0 },
            top_cpu,
            top_ram,
            net_down_bps,
            net_up_bps,
            net_history,
            brightness_pct: if mask.has(ServiceMask::BRIGHTNESS) { cached_brightness } else { None },
            brightness_screens: if mask.has(ServiceMask::BRIGHTNESS) { cached_screens } else { 0 },
            recent_files: if mask.has(ServiceMask::RECENT) { cached_recent.clone() } else { Vec::new() },
            dark_mode: cached_dark,
            dnd: cached_dnd,
            power_plan: cached_power_plan,
            bt_devices: if mask.has(ServiceMask::BT_BATTERY) { cached_bt.clone() } else { Vec::new() },
            ping_ms: cached_ping,
            ping_history: ping_history.clone(),
        };
        tx.send(AppEvent::DockTelemetry(snapshot));

        let guard = shared.wake_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !shared.stop.load(Ordering::Relaxed) && !shared.force.load(Ordering::Relaxed) {
            drop(shared.wake_cv.wait_timeout(guard, SAMPLE_INTERVAL));
        }
    }
}

/// Fixed local drives (`DRIVE_FIXED = 3`) with capacity and volume label.
pub fn read_disks() -> Vec<DiskStat> {
    const DRIVE_FIXED: u32 = 3;
    let bits = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for idx in 0..26u32 {
        if bits & (1 << idx) == 0 {
            continue;
        }
        let ch = (b'A' + idx as u8) as char;
        let root = format!("{ch}:\\");
        let root_w = HSTRING::from(&root);
        if unsafe { GetDriveTypeW(&root_w) } != DRIVE_FIXED {
            continue;
        }
        let mut free_avail = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        if unsafe { GetDiskFreeSpaceExW(&root_w, Some(&mut free_avail), Some(&mut total), Some(&mut total_free)) }.is_err()
            || total == 0
        {
            continue;
        }
        let mut vol_buf = [0u16; 128];
        let label = if unsafe {
            GetVolumeInformationW(&root_w, Some(&mut vol_buf), None, None, None, None)
        }
        .is_ok()
        {
            let len = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
            String::from_utf16_lossy(&vol_buf[..len])
        } else {
            String::new()
        };
        let used = total.saturating_sub(total_free);
        out.push(DiskStat {
            letter: format!("{ch}:"),
            label,
            used_bytes: used,
            total_bytes: total,
            pct: percent_u8(used, total),
        });
    }
    out
}

/// Reads the most recently accessed files from Windows' `%APPDATA%\Microsoft\Windows\Recent`.
pub fn read_recent_files(limit: usize) -> Vec<RecentFile> {
    let Ok(appdata) = std::env::var("APPDATA") else { return Vec::new() };
    let dir = PathBuf::from(appdata).join(r"Microsoft\Windows\Recent");
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut items: Vec<(std::time::SystemTime, RecentFile)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path.is_file() {
                return None;
            }
            let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case("lnk") {
                return None;
            }
            let stem = path.file_stem()?.to_string_lossy().to_string();
            if stem.is_empty() || stem.starts_with('.') {
                return None;
            }
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((modified, RecentFile { name: stem, path: path.to_string_lossy().into_owned() }))
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().take(limit).map(|(_, f)| f).collect()
}

/// Returns true when Windows Apps dark theme is active.
pub fn read_dark_mode() -> bool {
    read_number(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("AppsUseLightTheme"),
    )
    .is_none_or(|v| v == 0)
}

/// Toggles Windows Dark/Light theme and notifies running applications. Returns the new `dark_mode` state.
pub fn toggle_windows_theme() -> bool {
    let dark_now = read_dark_mode();
    let light_val = if dark_now { 1u32 } else { 0u32 };
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let _ = write_number(key, w!("AppsUseLightTheme"), light_val);
    let _ = write_number(key, w!("SystemUsesLightTheme"), light_val);
    let param = w!("ImmersiveColorSet");
    unsafe {
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(param.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            250,
            Some(&mut res),
        );
    }
    !dark_now
}

/// Reads Windows toast notification mute state (`ToastEnabled == 0`).
pub fn read_dnd() -> bool {
    read_number(
        w!(r"Software\Microsoft\Windows\CurrentVersion\PushNotifications"),
        w!("ToastEnabled"),
    ) == Some(0)
}

/// Toggles Windows Do Not Disturb (toast notifications on/off). Returns the new `dnd` state.
pub fn toggle_dnd() -> bool {
    let dnd_now = read_dnd();
    let toast_val = if dnd_now { 1u32 } else { 0u32 };
    let _ = write_number(
        w!(r"Software\Microsoft\Windows\CurrentVersion\PushNotifications"),
        w!("ToastEnabled"),
        toast_val,
    );
    !dnd_now
}

/// Launches Windows Touch Keyboard (`TabTip.exe`) with fallback to `osk.exe`.
pub fn open_touch_keyboard() {
    let tabtip = r"C:\Program Files\Common Files\microsoft shared\ink\TabTip.exe";
    if std::path::Path::new(tabtip).exists() {
        crate::controls::system::open(tabtip);
    } else if let Some(osk) = crate::controls::system::system32("osk.exe") {
        crate::controls::system::open(&osk);
    }
}

/// Locks the Windows session immediately without spawning `rundll32.exe`.
pub fn lock_workstation() {
    let _ = unsafe { windows::Win32::System::Shutdown::LockWorkStation() };
}

/// Puts the PC into Modern Standby / Sleep without spawning `rundll32.exe`.
pub fn sleep_pc() {
    let _ = unsafe { windows::Win32::System::Power::SetSuspendState(0, 1, 0) };
}

/// Shuts down Windows cleanly via `shutdown.exe /s /t 0`.
pub fn shutdown_pc() {
    if let Some(exe) = crate::controls::system::system32("shutdown.exe") {
        let _ = std::process::Command::new(exe).args(["/s", "/t", "0"]).spawn();
    }
}

/// Restarts Windows cleanly via `shutdown.exe /r /t 0`.
pub fn restart_pc() {
    if let Some(exe) = crate::controls::system::system32("shutdown.exe") {
        let _ = std::process::Command::new(exe).args(["/r", "/t", "0"]).spawn();
    }
}

/// Politely posts `WM_CLOSE` to every visible top-level user application window
/// (excluding Aurari Dock itself and core Windows shell windows). Returns count.
pub fn close_all_user_apps() -> usize {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongW,
        GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE, WS_EX_TOOLWINDOW,
    };
    use windows::core::BOOL;

    struct Ctx {
        my_pid: u32,
        closed: usize,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let ctx = &mut *(lparam.0 as *mut Ctx);
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            if GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.0.is_null()) {
                return BOOL(1);
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_TOOLWINDOW.0) != 0 {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == ctx.my_pid {
                return BOOL(1);
            }
            let mut buf = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut buf) as usize;
            let cls = String::from_utf16_lossy(&buf[..len]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow"
            ) {
                return BOOL(1);
            }
            if PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() {
                ctx.closed += 1;
            }
            BOOL(1)
        }
    }

    let mut ctx = Ctx { my_pid: unsafe { GetCurrentProcessId() }, closed: 0 };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM((&mut ctx as *mut Ctx) as isize));
    }
    ctx.closed
}

/// Terminates a user-mode process by PID (never PID 0, 4, or Aurari Dock itself).
pub fn end_process_pid(pid: u32) {
    let own = unsafe { GetCurrentProcessId() };
    if pid == 0 || pid == 4 || pid == own {
        return;
    }
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(h, 1);
            let _ = CloseHandle(h);
        }
    }
}

/// Returns `(num_items, total_bytes)` currently in Windows' Recycle Bin.
pub fn query_recycle_bin() -> (u64, u64) {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    if unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.is_ok() {
        (info.i64NumItems.max(0) as u64, info.i64Size.max(0) as u64)
    } else {
        (0, 0)
    }
}

/// Opens Windows' Recycle Bin folder in Explorer.
pub fn open_recycle_bin() {
    unsafe {
        ShellExecuteW(None, w!("open"), w!("shell:RecycleBinFolder"), None, None, SW_SHOWNORMAL);
    }
}

/// Opens a drive root (e.g. `"C:"`) in Windows Explorer.
pub fn open_drive(letter: &str) {
    let path = if letter.ends_with('\\') { letter.to_string() } else { format!("{letter}\\") };
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
}

/// Prevents Windows and the display from sleeping while `on` is true (0% idle CPU).
pub fn set_awake(on: bool) -> bool {
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe { SetThreadExecutionState(flags) }.0 != 0
}

const GUID_POWER_SAVER: windows::core::GUID = windows::core::GUID::from_u128(0xa1841308_3541_4fab_bc81_f71556f20b4a);
const GUID_BALANCED: windows::core::GUID = windows::core::GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const GUID_HIGH_PERF: windows::core::GUID = windows::core::GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

/// Reads the currently active Windows power scheme GUID without spawning a process.
pub fn active_power_plan() -> PowerPlanKind {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::System::Power::PowerGetActiveScheme;
    let mut ptr: *mut windows::core::GUID = std::ptr::null_mut();
    let res = unsafe { PowerGetActiveScheme(None, &mut ptr) };
    if res.is_err() || ptr.is_null() {
        return PowerPlanKind::Balanced;
    }
    let guid = unsafe { *ptr };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(ptr as *mut _)));
    }
    if guid == GUID_POWER_SAVER {
        PowerPlanKind::PowerSaver
    } else if guid == GUID_BALANCED {
        PowerPlanKind::Balanced
    } else if guid == GUID_HIGH_PERF {
        PowerPlanKind::HighPerformance
    } else {
        PowerPlanKind::Custom
    }
}

/// Switches the active Windows power scheme.
pub fn set_power_plan(plan: PowerPlanKind) -> bool {
    use windows::Win32::System::Power::PowerSetActiveScheme;
    let guid = match plan {
        PowerPlanKind::PowerSaver => &GUID_POWER_SAVER,
        PowerPlanKind::Balanced => &GUID_BALANCED,
        PowerPlanKind::HighPerformance => &GUID_HIGH_PERF,
        PowerPlanKind::Custom => return false,
    };
    unsafe { PowerSetActiveScheme(None, Some(guid)) }.is_ok()
}

/// Reads connected Bluetooth devices and their reported battery percentages.
pub fn read_bt_batteries() -> Vec<BtBatteryStat> {
    let devs = crate::controls::bluetooth::devices();
    let mut out = Vec::new();
    for d in devs.into_iter().filter(|d| d.connected).take(6) {
        let battery = crate::controls::bluetooth::battery_of(&d.address);
        out.push(BtBatteryStat {
            name: d.name,
            address: d.address,
            connected: d.connected,
            battery,
        });
    }
    out
}

/// Measures TCP connect latency (ms) to Cloudflare/Google DNS with a short timeout.
pub fn measure_ping_ms() -> Option<u32> {
    use std::net::{SocketAddr, TcpStream};
    for addr_str in ["1.1.1.1:443", "8.8.8.8:53"] {
        let Ok(addr) = addr_str.parse::<SocketAddr>() else { continue };
        let start = Instant::now();
        if TcpStream::connect_timeout(&addr, Duration::from_millis(750)).is_ok() {
            return Some(start.elapsed().as_millis().max(1) as u32);
        }
    }
    None
}

/// Empties the Recycle Bin silently on a worker thread and invokes `on_done` when finished.
pub fn empty_recycle_bin_async(on_done: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("empty-bin".into()).spawn(move || {
        let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
        let _ = unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), flags) };
        on_done();
    });
}

/// Integer percentage `0..=100` from `used / total`.
pub fn percent_u8(used: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    ((used as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u8
}

/// Compact human-readable byte size: `"42.6 MB"`, `"182 GB"`, `"1.2 TB"`.
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.0} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else if b < TB {
        let g = b / GB;
        if g < 100.0 { format!("{g:.1} GB") } else { format!("{g:.0} GB") }
    } else {
        format!("{:.2} TB", b / TB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_mask_combines_and_checks_bits() {
        let m = ServiceMask::GPU_TEMP.or(ServiceMask::STORAGE).or(ServiceMask::TOP_PROCS);
        assert!(m.has(ServiceMask::GPU_TEMP));
        assert!(m.has(ServiceMask::STORAGE));
        assert!(m.has(ServiceMask::TOP_PROCS));
        assert!(!m.has(ServiceMask::CPU));
        assert!(!m.is_empty());
        assert!(ServiceMask::NONE.is_empty());
    }

    #[test]
    fn percent_u8_handles_zero_and_clamps() {
        assert_eq!(percent_u8(0, 0), 0);
        assert_eq!(percent_u8(50, 200), 25);
        assert_eq!(percent_u8(250, 200), 100);
    }

    #[test]
    fn format_bytes_formats_clean_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(4 * 1024), "4 KB");
        assert_eq!(format_bytes(42_600_000), "40.6 MB");
        assert_eq!(format_bytes(24 * 1024 * 1024 * 1024), "24.0 GB");
        assert_eq!(format_bytes(200 * 1024 * 1024 * 1024), "200 GB");
    }
}
