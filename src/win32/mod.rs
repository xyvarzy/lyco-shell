pub mod appbar;
pub mod desktops;
pub mod dock;
pub mod dock_preview;
pub mod dpapi;
pub mod enum_windows;
pub mod gpu_context;
pub mod hotkey;
pub mod keyboard_hook;
pub mod renderer;
pub mod system_status;
pub mod thumbnail;
pub mod tray;
pub mod window;

use std::cell::Cell;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage, WM_HOTKEY,
    WM_QUIT,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OutputDebugStringW(lpOutputString: *const u16);
}

thread_local! {
    /// Tracks active `run_caught_ffi` depth on the current thread so the process-wide panic hook
    /// does not destroy the system tray icon or unhide the taskbar when a panic is about to be
    /// caught and recovered by `catch_unwind`.
    static CAUGHT_FFI_DEPTH: Cell<u32> = const { Cell::new(0) };
}

struct CaughtFfiGuard;

impl Drop for CaughtFfiGuard {
    fn drop(&mut self) {
        CAUGHT_FFI_DEPTH.with(|depth| {
            depth.set(depth.get().saturating_sub(1));
        });
    }
}

/// Runs `f` inside `std::panic::catch_unwind` while marking the current thread as inside a
/// recoverable caught boundary (so the global panic hook logs the panic without removing the
/// tray icon or tearing down shell state).
pub fn run_caught_ffi<F, R>(f: F) -> std::thread::Result<R>
where
    F: FnOnce() -> R,
{
    CAUGHT_FFI_DEPTH.with(|depth| {
        depth.set(depth.get().saturating_add(1));
    });
    let _guard = CaughtFfiGuard;
    catch_unwind(AssertUnwindSafe(f))
}

/// Returns `true` when the current thread is unwinding inside [`run_caught_ffi`].
pub fn is_inside_caught_ffi() -> bool {
    CAUGHT_FFI_DEPTH.with(|depth| depth.get() > 0)
}

/// Extracts a human-readable message from a boxed `catch_unwind` panic payload.
pub fn extract_panic_payload(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

/// Appends a diagnostic panic/fault record to `%APPDATA%\lyco-shell\lyco-panic.log`
/// (falling back to `%LOCALAPPDATA%\lyco-shell\lyco-panic.log`) and emits it to
/// `OutputDebugStringW`. Never panics.
pub fn write_panic_diagnostic(entry: &str) {
    let mut wide: Vec<u16> = format!("[lyco-shell] {entry}\r\n").encode_utf16().collect();
    wide.push(0);
    unsafe {
        OutputDebugStringW(wide.as_ptr());
    }

    let base_dir = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()));
    let Some(base) = base_dir else {
        return;
    };
    let dir = PathBuf::from(base).join("lyco-shell");
    let _ = std::fs::create_dir_all(&dir);
    let log_path = dir.join("lyco-panic.log");
    let ts_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        let _ = writeln!(file, "[{ts_ms}] {entry}");
    }
}

use self::dock::DockEvent;
use self::dock_preview::DockPreviewEvent;
use self::hotkey::HotkeyAction;
use self::keyboard_hook::SwitcherEvent;
use self::tray::TrayEvent;
use self::window::{AppBarEvent, MouseEvent};

/// Activates `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` for crisp multi-monitor rendering.
pub fn enable_per_monitor_dpi_v2() {
    // SAFETY: Safe process-wide Win32 DPI awareness call invoked at startup before creating HWNDs.
    match unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        Ok(()) => tracing::info!("Enabled DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2"),
        Err(err) => {
            // Can return E_ACCESSDENIED if already set via manifest; log and continue safely.
            tracing::warn!(
                error = %err,
                "SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) returned an error (possibly already set)"
            );
        }
    }
}

/// RAII guard for apartment-threaded COM initialization on the main UI thread.
pub struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    pub fn init_apartment_threaded() -> Result<Self, String> {
        // SAFETY: Initializes COM STA on the current thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else {
            Err(format!(
                "CoInitializeEx(COINIT_APARTMENTTHREADED) failed: {hr:?}"
            ))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Balances a successful `CoInitializeEx` on the same thread.
            unsafe { CoUninitialize() };
            tracing::debug!("Uninitialized COM on UI thread");
        }
    }
}

/// Event yielded by the Win32 message queue to the shell state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PumpEvent {
    /// No message was handled or a normal window message was dispatched.
    Dispatched,
    /// A global hotkey chord fired.
    Hotkey(HotkeyAction),
    /// An Alt+Tab keyboard hook event arrived via `PostMessageW`.
    Switcher(SwitcherEvent),
    /// A mouse hover, leave, click, or wheel event arrived on the overlay window.
    Mouse(MouseEvent),
    /// A pointer, timer, repaint, or desktop-change event arrived on the Floating Bottom Dock.
    Dock(DockEvent),
    /// A pointer or paint event arrived on the Floating Dock's Hover Window Preview popup.
    DockPreview(DockPreviewEvent),
    /// A System Tray icon interaction arrived from the Windows Notification Area.
    Tray(TrayEvent),
    /// A top-edge AppBar / notch visibility notification (`WM_APPBAR_CALLBACK`, `SPI_SETWORKAREA`, poll).
    AppBar(AppBarEvent),
    /// `WM_QUIT` or fatal `GetMessageW` error signaled exit.
    Quit,
}

/// Blocks in the OS kernel (`GetMessageW`) consuming 0% CPU until at least one Win32 message
/// arrives, then translates/dispatches it and returns the resulting [`PumpEvent`].
pub fn wait_and_dispatch_one() -> PumpEvent {
    if let Some(mouse_ev) = window::pop_pending_mouse_event() {
        return PumpEvent::Mouse(mouse_ev);
    }
    if let Some(appbar_ev) = window::pop_pending_appbar_event() {
        return PumpEvent::AppBar(appbar_ev);
    }
    if let Some(dock_ev) = dock::pop_pending_event() {
        return PumpEvent::Dock(dock_ev);
    }
    if let Some(prev_ev) = dock_preview::pop_pending_event() {
        return PumpEvent::DockPreview(prev_ev);
    }
    if let Some(tray_ev) = tray::pop_pending_event() {
        return PumpEvent::Tray(tray_ev);
    }

    let mut msg = MSG::default();
    // SAFETY: Blocks on the calling thread's Win32 message queue; `msg` is valid stack storage.
    let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
    if ret.0 <= 0 {
        if ret.0 < 0 {
            tracing::error!("GetMessageW returned -1; terminating message loop");
        }
        return PumpEvent::Quit;
    }

    handle_fetched_message(&msg)
}

/// Non-blockingly polls and removes at most one pending message via `PeekMessageW(..., PM_REMOVE)`.
/// Returns `None` immediately if both the internal mouse queue and Win32 thread queue are empty.
pub fn poll_and_dispatch_one() -> Option<PumpEvent> {
    if let Some(mouse_ev) = window::pop_pending_mouse_event() {
        return Some(PumpEvent::Mouse(mouse_ev));
    }
    if let Some(appbar_ev) = window::pop_pending_appbar_event() {
        return Some(PumpEvent::AppBar(appbar_ev));
    }
    if let Some(dock_ev) = dock::pop_pending_event() {
        return Some(PumpEvent::Dock(dock_ev));
    }
    if let Some(prev_ev) = dock_preview::pop_pending_event() {
        return Some(PumpEvent::DockPreview(prev_ev));
    }
    if let Some(tray_ev) = tray::pop_pending_event() {
        return Some(PumpEvent::Tray(tray_ev));
    }

    let mut msg = MSG::default();
    // SAFETY: Non-blocking poll of the calling thread's Win32 message queue.
    let has_msg = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool();
    if !has_msg {
        return None;
    }
    if msg.message == WM_QUIT {
        return Some(PumpEvent::Quit);
    }

    Some(handle_fetched_message(&msg))
}

fn handle_fetched_message(msg: &MSG) -> PumpEvent {
    if msg.message == WM_HOTKEY {
        let hotkey_id = msg.wParam.0 as i32;
        if let Some(action) = HotkeyAction::from_id(hotkey_id) {
            return PumpEvent::Hotkey(action);
        }
    }

    if let Some(switcher_event) = SwitcherEvent::decode_message(msg.message, msg.wParam) {
        return PumpEvent::Switcher(switcher_event);
    }

    // SAFETY: Standard Win32 message translation and dispatch to `overlay_wnd_proc`.
    unsafe {
        let _ = TranslateMessage(msg);
        DispatchMessageW(msg);
    }

    if let Some(mouse_ev) = window::pop_pending_mouse_event() {
        return PumpEvent::Mouse(mouse_ev);
    }
    if let Some(appbar_ev) = window::pop_pending_appbar_event() {
        return PumpEvent::AppBar(appbar_ev);
    }
    if let Some(dock_ev) = dock::pop_pending_event() {
        return PumpEvent::Dock(dock_ev);
    }
    if let Some(prev_ev) = dock_preview::pop_pending_event() {
        return PumpEvent::DockPreview(prev_ev);
    }
    if let Some(tray_ev) = tray::pop_pending_event() {
        return PumpEvent::Tray(tray_ev);
    }

    PumpEvent::Dispatched
}
