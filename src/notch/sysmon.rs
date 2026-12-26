//! Lightweight, strictly lazy-polling Windows System Monitor (`CPU`, `Memory`, `Disk`, `GPU`)
//! for the Activity Monitor side-panel in `lyco-notch`.
//!
//! Design guarantees:
//! - **Zero background overhead**: when `SetActive(false)` (panel closed, another tab active,
//!   or Notch collapsed), the worker blocks indefinitely on `mpsc::Receiver::recv()` with all
//!   PDH query handles closed — 0% CPU and never wakes a sleeping dGPU.
//! - **dGPU priority**: enumerates hardware DXGI adapters excluding software renderers
//!   (`DXGI_ADAPTER_FLAG_SOFTWARE` / Microsoft Basic Render Driver), preferring discrete GPUs
//!   (NVIDIA / AMD / high-VRAM discrete) with largest dedicated VRAM, falling back to iGPU.
//! - **Zero extra crate dependencies**: uses Win32 `GetSystemTimes`, `GlobalMemoryStatusEx`,
//!   `GetDiskFreeSpaceExW`, DXGI `CreateDXGIFactory1`, and dynamically loaded `pdh.dll`.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{FILETIME, FreeLibrary, HMODULE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::{PCSTR, w};

/// Custom Win32 message posted to `NotchWindow` when a fresh [`SysMonSnapshot`] is ready.
pub const WM_APP_NOTCH_SYSMON_EVENT: u32 = WM_APP + 110;

/// Polling cadence while the System Monitor panel is visibly extended.
const SYSMON_POLL_INTERVAL: Duration = Duration::from_millis(1200);
/// Short warm-up delay for the very first delta sample after opening the panel.
const SYSMON_INITIAL_DELTA_DELAY: Duration = Duration::from_millis(260);
/// Dedicated VRAM threshold (`512 MiB`) separating discrete GPUs from integrated GPUs.
const DGPU_MIN_DEDICATED_VRAM_BYTES: u64 = 512 * 1024 * 1024;
const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Immutable UI snapshot delivered to `NotchState` on the UI thread.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SysMonSnapshot {
    pub has_sample: bool,
    pub cpu_percent: Option<f32>,
    pub memory_percent: Option<f32>,
    pub memory_used_gb: f32,
    pub memory_total_gb: f32,
    pub disk_percent: Option<f32>,
    pub disk_detail: String,
    pub gpu_percent: Option<f32>,
    pub gpu_label: String,
}

#[derive(Debug, Clone)]
struct GpuAdapterInfo {
    luid_high: i32,
    luid_low: u32,
    is_discrete: bool,
    short_name: String,
}

impl GpuAdapterInfo {
    fn ui_label(&self) -> String {
        let kind = if self.is_discrete { "dGPU" } else { "iGPU" };
        if self.short_name.is_empty() {
            kind.to_owned()
        } else {
            format!("{kind} \u{00B7} {}", self.short_name)
        }
    }
}

enum SysMonCmd {
    SetActive(bool),
    Shutdown,
}

/// Lightweight cloneable handle used by `NotchWindow` to toggle lazy polling on/off.
#[derive(Clone)]
pub struct SysMonRequester {
    tx: mpsc::Sender<SysMonCmd>,
}

impl SysMonRequester {
    pub fn set_active(&self, active: bool) {
        let _ = self.tx.send(SysMonCmd::SetActive(active));
    }
}

/// Background worker owning the System Monitor polling thread.
pub struct SysMonWorkerHandle {
    tx: mpsc::Sender<SysMonCmd>,
    join: Option<JoinHandle<()>>,
}

impl SysMonWorkerHandle {
    pub fn spawn(hwnd: HWND) -> (Self, SysMonRequester, Receiver<SysMonSnapshot>) {
        let (cmd_tx, cmd_rx) = mpsc::channel::<SysMonCmd>();
        let (snap_tx, snap_rx) = mpsc::sync_channel::<SysMonSnapshot>(4);
        let hwnd_raw = hwnd.0 as isize;
        let requester = SysMonRequester { tx: cmd_tx.clone() };

        let join = thread::Builder::new()
            .name("lyco-notch-sysmon".to_owned())
            .spawn(move || sysmon_worker_loop(hwnd_raw, cmd_rx, snap_tx))
            .ok();

        (
            Self { tx: cmd_tx, join },
            requester,
            snap_rx,
        )
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(SysMonCmd::Shutdown);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SysMonWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn sysmon_worker_loop(
    hwnd_raw: isize,
    cmd_rx: Receiver<SysMonCmd>,
    snap_tx: SyncSender<SysMonSnapshot>,
) {
    let mut active = false;
    let mut gpu_info: Option<Option<GpuAdapterInfo>> = None;
    let mut pdh_session: Option<PdhSession> = None;
    let mut prev_cpu: Option<CpuTimes> = None;
    let mut first_sample_pending = false;

    loop {
        if !active {
            // Release all PDH handles while inactive so we consume 0% CPU and never wake dGPU.
            pdh_session = None;
            prev_cpu = None;
            first_sample_pending = false;

            match cmd_rx.recv() {
                Ok(SysMonCmd::SetActive(true)) => {
                    active = true;
                    first_sample_pending = true;
                }
                Ok(SysMonCmd::SetActive(false)) => {}
                Ok(SysMonCmd::Shutdown) | Err(_) => break,
            }
            continue;
        }

        // Lazy-probe DXGI adapters only once, and only after the user opens System Monitor.
        let selected_gpu = gpu_info.get_or_insert_with(detect_preferred_gpu);

        if pdh_session.is_none() {
            pdh_session = PdhSession::open(selected_gpu.as_ref());
        }
        if prev_cpu.is_none() {
            prev_cpu = read_cpu_times();
            if let Some(ref mut pdh) = pdh_session {
                pdh.collect();
            }
        }

        // Wait briefly for the first delta (260 ms), then steady 1200 ms cadence.
        let wait = if first_sample_pending {
            first_sample_pending = false;
            SYSMON_INITIAL_DELTA_DELAY
        } else {
            SYSMON_POLL_INTERVAL
        };

        match cmd_rx.recv_timeout(wait) {
            Ok(SysMonCmd::SetActive(false)) => {
                active = false;
                continue;
            }
            Ok(SysMonCmd::SetActive(true)) => {}
            Ok(SysMonCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }

        // Collect all 4 metrics safely (never panicking; missing sensors fall back to `None`).
        let cur_cpu = read_cpu_times();
        let cpu_percent = match (prev_cpu, cur_cpu) {
            (Some(p), Some(c)) => compute_cpu_percent(p, c),
            _ => None,
        };
        prev_cpu = cur_cpu;

        let (memory_percent, memory_used_gb, memory_total_gb) = read_memory_status();
        let (drive_used_pct, drive_free_gb, drive_total_gb) = read_system_drive_space();

        let (pdh_disk_pct, pdh_gpu_pct) = if let Some(ref mut pdh) = pdh_session {
            pdh.collect();
            (pdh.read_disk_percent(), pdh.read_gpu_percent())
        } else {
            (None, None)
        };

        let disk_percent = pdh_disk_pct.or(drive_used_pct);
        let disk_detail = if drive_total_gb > 0.1 {
            format!("C: {:.0} GB free", drive_free_gb)
        } else {
            String::new()
        };

        let gpu_label = selected_gpu
            .as_ref()
            .map(GpuAdapterInfo::ui_label)
            .unwrap_or_else(|| "GPU".to_owned());

        let snapshot = SysMonSnapshot {
            has_sample: true,
            cpu_percent,
            memory_percent,
            memory_used_gb,
            memory_total_gb,
            disk_percent,
            disk_detail,
            gpu_percent: pdh_gpu_pct,
            gpu_label,
        };

        let _ = snap_tx.try_send(snapshot);
        if hwnd_raw != 0 {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            // SAFETY: Posting custom `WM_APP_NOTCH_SYSMON_EVENT` to live Notch HWND is thread-safe.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_NOTCH_SYSMON_EVENT, WPARAM(0), LPARAM(0)) };
        }
    }
}

#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    kernel: u64,
    user: u64,
}

#[inline]
fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn read_cpu_times() -> Option<CpuTimes> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: Stack-allocated `FILETIME` pointers valid for duration of call.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some(CpuTimes {
        idle: filetime_to_u64(idle),
        kernel: filetime_to_u64(kernel),
        user: filetime_to_u64(user),
    })
}

fn compute_cpu_percent(prev: CpuTimes, cur: CpuTimes) -> Option<f32> {
    let d_idle = cur.idle.saturating_sub(prev.idle);
    let d_kernel = cur.kernel.saturating_sub(prev.kernel);
    let d_user = cur.user.saturating_sub(prev.user);
    let total = d_kernel.saturating_add(d_user);
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(d_idle);
    let pct = ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32;
    Some(pct)
}

fn read_memory_status() -> (Option<f32>, f32, f32) {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status.dwLength` is initialized to `size_of::<MEMORYSTATUSEX>()`.
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 {
        return (None, 0.0, 0.0);
    }
    let total_gb = (status.ullTotalPhys as f64 / BYTES_PER_GIB) as f32;
    let used_bytes = status.ullTotalPhys.saturating_sub(status.ullAvailPhys);
    let used_gb = (used_bytes as f64 / BYTES_PER_GIB) as f32;
    let pct = ((used_bytes as f64 / status.ullTotalPhys as f64) * 100.0).clamp(0.0, 100.0) as f32;
    (Some(pct), used_gb, total_gb)
}

fn read_system_drive_space() -> (Option<f32>, f32, f32) {
    let mut free_avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: Null-terminated UTF-16 path `"C:\\"` and valid writable u64 out-pointers.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            w!("C:\\"),
            Some(&mut free_avail),
            Some(&mut total),
            Some(&mut total_free),
        )
    }
    .is_ok();
    if !ok || total == 0 {
        return (None, 0.0, 0.0);
    }
    let free_gb = (total_free as f64 / BYTES_PER_GIB) as f32;
    let total_gb = (total as f64 / BYTES_PER_GIB) as f32;
    let used = total.saturating_sub(total_free);
    let used_pct = ((used as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32;
    (Some(used_pct), free_gb, total_gb)
}

/// Enumerates DXGI hardware adapters (excluding software renderers like Microsoft Basic Render
/// Driver), prioritizing discrete GPUs (NVIDIA / AMD / high-VRAM discrete) with the largest
/// dedicated VRAM, and falling back to the best available integrated GPU.
fn detect_preferred_gpu() -> Option<GpuAdapterInfo> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut best_dgpu: Option<(u64, GpuAdapterInfo)> = None;
    let mut best_igpu: Option<(u64, u64, GpuAdapterInfo)> = None;

    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx = idx.saturating_add(1);
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };

        // Exclude software renderers (e.g. Microsoft Basic Render Driver).
        if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
            continue;
        }
        let raw_name = utf16_z_to_string(&desc.Description);
        if raw_name.to_ascii_lowercase().contains("basic render") {
            continue;
        }

        let vram = desc.DedicatedVideoMemory as u64;
        let shared = desc.SharedSystemMemory as u64;
        let vendor = desc.VendorId;
        // NVIDIA (0x10DE) or AMD (0x1002) with >= 512 MiB dedicated VRAM, or any adapter with >= 1 GiB VRAM.
        let is_discrete = ((vendor == 0x10DE || vendor == 0x1002)
            && vram >= DGPU_MIN_DEDICATED_VRAM_BYTES)
            || vram >= (2 * DGPU_MIN_DEDICATED_VRAM_BYTES);

        let info = GpuAdapterInfo {
            luid_high: desc.AdapterLuid.HighPart,
            luid_low: desc.AdapterLuid.LowPart,
            is_discrete,
            short_name: shorten_gpu_name(&raw_name),
        };

        if is_discrete {
            let replace = best_dgpu
                .as_ref()
                .is_none_or(|(best_vram, _)| vram > *best_vram);
            if replace {
                best_dgpu = Some((vram, info));
            }
        } else {
            let replace = best_igpu.as_ref().is_none_or(|(bv, bs, _)| {
                vram > *bv || (vram == *bv && shared > *bs)
            });
            if replace {
                best_igpu = Some((vram, shared, info));
            }
        }
    }

    best_dgpu
        .map(|(_, info)| info)
        .or_else(|| best_igpu.map(|(_, _, info)| info))
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_owned()
}

fn shorten_gpu_name(raw: &str) -> String {
    let cleaned = raw
        .replace("NVIDIA GeForce ", "")
        .replace("NVIDIA ", "")
        .replace("AMD Radeon(TM) ", "Radeon ")
        .replace("AMD Radeon ", "Radeon ")
        .replace("Intel(R) ", "Intel ")
        .replace(" Laptop GPU", "")
        .replace(" Graphics", "");
    let trimmed = cleaned.trim();
    if trimmed.len() <= 16 {
        trimmed.to_owned()
    } else {
        trimmed.chars().take(16).collect()
    }
}

// ── Lightweight dynamic PDH (`pdh.dll`) wrapper for Disk % and per-LUID GPU % ──

const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_CSTATUS_VALID_DATA: u32 = 0x0000_0000;
const PDH_CSTATUS_NEW_DATA: u32 = 0x0000_0001;
const PDH_MORE_DATA: u32 = 0x8000_07D2;

#[repr(C)]
union PdhFmtCounterValueUnion {
    long_val: i32,
    double_val: f64,
    large_val: i64,
    ptr_val: *const u16,
}

#[repr(C)]
struct PdhFmtCounterValue {
    c_status: u32,
    value: PdhFmtCounterValueUnion,
}

#[repr(C)]
struct PdhFmtCounterValueItemW {
    sz_name: *const u16,
    fmt_value: PdhFmtCounterValue,
}

type FnPdhOpenQueryW = unsafe extern "system" fn(*const u16, usize, *mut isize) -> u32;
type FnPdhAddEnglishCounterW =
    unsafe extern "system" fn(isize, *const u16, usize, *mut isize) -> u32;
type FnPdhCollectQueryData = unsafe extern "system" fn(isize) -> u32;
type FnPdhGetFormattedCounterValue =
    unsafe extern "system" fn(isize, u32, *mut u32, *mut PdhFmtCounterValue) -> u32;
type FnPdhGetFormattedCounterArrayW = unsafe extern "system" fn(
    isize,
    u32,
    *mut u32,
    *mut u32,
    *mut PdhFmtCounterValueItemW,
) -> u32;
type FnPdhCloseQuery = unsafe extern "system" fn(isize) -> u32;

struct PdhApi {
    module: HMODULE,
    open_query: FnPdhOpenQueryW,
    add_english_counter: FnPdhAddEnglishCounterW,
    collect_query_data: FnPdhCollectQueryData,
    get_formatted_value: FnPdhGetFormattedCounterValue,
    get_formatted_array: FnPdhGetFormattedCounterArrayW,
    close_query: FnPdhCloseQuery,
}

impl PdhApi {
    fn load() -> Option<Self> {
        // SAFETY: Loads standard Windows `pdh.dll` and resolves well-known C exports.
        let module = unsafe { LoadLibraryW(w!("pdh.dll")) }.ok()?;
        unsafe {
            let open_query = GetProcAddress(module, PCSTR(c"PdhOpenQueryW".as_ptr().cast()))?;
            let add_english_counter =
                GetProcAddress(module, PCSTR(c"PdhAddEnglishCounterW".as_ptr().cast()))?;
            let collect_query_data =
                GetProcAddress(module, PCSTR(c"PdhCollectQueryData".as_ptr().cast()))?;
            let get_formatted_value =
                GetProcAddress(module, PCSTR(c"PdhGetFormattedCounterValue".as_ptr().cast()))?;
            let get_formatted_array =
                GetProcAddress(module, PCSTR(c"PdhGetFormattedCounterArrayW".as_ptr().cast()))?;
            let close_query = GetProcAddress(module, PCSTR(c"PdhCloseQuery".as_ptr().cast()))?;

            Some(Self {
                module,
                open_query: std::mem::transmute(open_query),
                add_english_counter: std::mem::transmute(add_english_counter),
                collect_query_data: std::mem::transmute(collect_query_data),
                get_formatted_value: std::mem::transmute(get_formatted_value),
                get_formatted_array: std::mem::transmute(get_formatted_array),
                close_query: std::mem::transmute(close_query),
            })
        }
    }
}

impl Drop for PdhApi {
    fn drop(&mut self) {
        if !self.module.is_invalid() {
            let _ = unsafe { FreeLibrary(self.module) };
        }
    }
}

struct PdhSession {
    api: PdhApi,
    query: isize,
    disk_counter: isize,
    gpu_counter: isize,
    array_buf: Vec<u8>,
}

impl PdhSession {
    fn open(gpu: Option<&GpuAdapterInfo>) -> Option<Self> {
        let api = PdhApi::load()?;
        let mut query: isize = 0;
        if unsafe { (api.open_query)(std::ptr::null(), 0, &mut query) } != 0 || query == 0 {
            return None;
        }

        let mut disk_counter: isize = 0;
        let disk_path: Vec<u16> = "\\PhysicalDisk(_Total)\\% Disk Time\0"
            .encode_utf16()
            .collect();
        let disk_rc = unsafe { (api.add_english_counter)(query, disk_path.as_ptr(), 0, &mut disk_counter) };
        if disk_rc != 0 {
            disk_counter = 0;
        }

        let mut gpu_counter: isize = 0;
        let gpu_path_str = if let Some(g) = gpu {
            format!(
                "\\GPU Engine(*luid_0x{:08X}_0x{:08X}*engtype_3D)\\Utilization Percentage\0",
                g.luid_high as u32, g.luid_low
            )
        } else {
            "\\GPU Engine(*engtype_3D)\\Utilization Percentage\0".to_owned()
        };
        let gpu_path: Vec<u16> = gpu_path_str.encode_utf16().collect();
        let gpu_rc = unsafe { (api.add_english_counter)(query, gpu_path.as_ptr(), 0, &mut gpu_counter) };
        if gpu_rc != 0 {
            gpu_counter = 0;
        }

        Some(Self {
            api,
            query,
            disk_counter,
            gpu_counter,
            array_buf: Vec::new(),
        })
    }

    fn collect(&mut self) {
        let _ = unsafe { (self.api.collect_query_data)(self.query) };
    }

    fn read_disk_percent(&self) -> Option<f32> {
        if self.disk_counter == 0 {
            return None;
        }
        let mut val = PdhFmtCounterValue {
            c_status: 0,
            value: PdhFmtCounterValueUnion { double_val: 0.0 },
        };
        let rc = unsafe {
            (self.api.get_formatted_value)(
                self.disk_counter,
                PDH_FMT_DOUBLE,
                std::ptr::null_mut(),
                &mut val,
            )
        };
        if rc != 0
            || (val.c_status != PDH_CSTATUS_VALID_DATA && val.c_status != PDH_CSTATUS_NEW_DATA)
        {
            return None;
        }
        let d = unsafe { val.value.double_val };
        if !d.is_finite() {
            return None;
        }
        Some(d.clamp(0.0, 100.0) as f32)
    }

    fn read_gpu_percent(&mut self) -> Option<f32> {
        if self.gpu_counter == 0 {
            return None;
        }
        let mut buf_size: u32 = 0;
        let mut item_count: u32 = 0;
        let rc = unsafe {
            (self.api.get_formatted_array)(
                self.gpu_counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                std::ptr::null_mut(),
            )
        };
        if rc != PDH_MORE_DATA || buf_size == 0 {
            return Some(0.0);
        }
        let needed = buf_size as usize;
        if self.array_buf.len() < needed {
            self.array_buf.resize(needed, 0);
        }
        let rc2 = unsafe {
            (self.api.get_formatted_array)(
                self.gpu_counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                self.array_buf.as_mut_ptr().cast::<PdhFmtCounterValueItemW>(),
            )
        };
        if rc2 != 0 {
            return None;
        }
        let items_ptr = self.array_buf.as_ptr().cast::<PdhFmtCounterValueItemW>();
        let mut sum = 0.0_f64;
        for i in 0..(item_count as usize) {
            let item = unsafe { &*items_ptr.add(i) };
            if item.fmt_value.c_status == PDH_CSTATUS_VALID_DATA
                || item.fmt_value.c_status == PDH_CSTATUS_NEW_DATA
            {
                let v = unsafe { item.fmt_value.value.double_val };
                if v.is_finite() && v > 0.0 {
                    sum += v;
                }
            }
        }
        Some(sum.clamp(0.0, 100.0) as f32)
    }
}

impl Drop for PdhSession {
    fn drop(&mut self) {
        if self.query != 0 {
            let _ = unsafe { (self.api.close_query)(self.query) };
        }
    }
}
