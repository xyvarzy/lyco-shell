#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod anim;
pub mod config;
pub mod shell;
pub mod win32;

use std::backtrace::Backtrace;
use std::fs::{self, OpenOptions};
use std::process::ExitCode;
use std::sync::Mutex;

use tracing_subscriber::Layer;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::{PCWSTR, w};

const SINGLE_INSTANCE_MUTEX_NAME: PCWSTR = w!(r"Local\LycoShellSingleInstanceMutex");

/// RAII guard holding the named Win32 single-instance mutex for the lifetime of `main()`.
struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Attempts to acquire the named single-instance mutex.
    /// Returns `Ok(None)` when another `lyco-shell` instance is already running.
    fn acquire() -> Result<Option<Self>, String> {
        // SAFETY: Creates or opens a named local Win32 mutex with default security attributes.
        let result = unsafe { CreateMutexW(None, false, SINGLE_INSTANCE_MUTEX_NAME) };
        let last_err = unsafe { GetLastError() };

        match result {
            Ok(handle) => {
                if last_err == ERROR_ALREADY_EXISTS {
                    if !handle.is_invalid() {
                        // SAFETY: Closes our duplicate handle to the already-existing mutex.
                        let _ = unsafe { CloseHandle(handle) };
                    }
                    return Ok(None);
                }
                Ok(Some(Self { handle }))
            }
            Err(err) => {
                if last_err == ERROR_ALREADY_EXISTS {
                    return Ok(None);
                }
                Err(format!("CreateMutexW failed: {err}"))
            }
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: Releases the process's handle to the named single-instance mutex.
            let _ = unsafe { CloseHandle(self.handle) };
        }
    }
}

fn main() -> ExitCode {
    // Acquire the single-instance guard BEFORE opening/truncating the log file or touching
    // the taskbar, so a second launch exits silently without disturbing the active instance.
    let _instance_guard = match SingleInstanceGuard::acquire() {
        Ok(Some(guard)) => guard,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("lyco-shell: single-instance mutex check failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    init_logging();
    install_panic_hook();
    win32::enable_per_monitor_dpi_v2();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        log_path = %config::log_file_path().display(),
        "Starting lyco-shell (Milestone 5 Phase 2 - Production-Ready v1.0)"
    );

    let mut app = match shell::ShellApp::init() {
        Ok(app) => app,
        Err(err) => {
            tracing::error!(error = %err, "Failed to initialize lyco-shell");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = app.run() {
        tracing::error!(error = %err, "lyco-shell exited with runtime error");
        return ExitCode::FAILURE;
    }

    tracing::info!("lyco-shell exited cleanly");
    ExitCode::SUCCESS
}

/// Initializes `tracing-subscriber` writing to `%APPDATA%\lyco-shell\lyco-shell.log`
/// (truncated on each new session, with ANSI escape sequences disabled), plus `stderr`
/// on debug builds where a console window is attached.
fn init_logging() {
    let log_path = config::log_file_path();
    if let Some(parent) = log_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }

    let file_layer = match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)
    {
        Ok(file) => Some(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(Mutex::new(file))
                .with_target(true)
                .with_filter(LevelFilter::DEBUG),
        ),
        Err(err) => {
            eprintln!(
                "lyco-shell: failed to open `{}` for logging: {err}",
                log_path.display()
            );
            None
        }
    };

    #[cfg(debug_assertions)]
    {
        let stderr_layer = tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_target(true)
            .with_filter(LevelFilter::INFO);
        tracing_subscriber::registry()
            .with(stderr_layer)
            .with(file_layer)
            .init();
    }

    #[cfg(not(debug_assertions))]
    {
        tracing_subscriber::registry().with(file_layer).init();
    }
}

/// Installs a panic hook that:
/// 1. Restores all staged windows, forces `Shell_TrayWnd`/`Shell_SecondaryTrayWnd` visible,
///    and deletes the system tray icon (`NIM_DELETE`).
/// 2. Records the panic payload, source location, thread name, and backtrace to `lyco-shell.log`.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|panic_info| {
        // Emergency cleanup first so desktop & taskbar are always restored even if logging fails.
        win32::window::emergency_hide_overlay_window();
        shell::emergency_restore_staged_windows();
        win32::dock::force_restore_windows_taskbar();
        win32::tray_icon::emergency_remove_tray_icon();

        let payload = if let Some(msg) = panic_info.payload().downcast_ref::<&str>() {
            *msg
        } else if let Some(msg) = panic_info.payload().downcast_ref::<String>() {
            msg.as_str()
        } else {
            "non-string panic payload"
        };

        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("unnamed");
        let backtrace = Backtrace::force_capture();

        if let Some(loc) = panic_info.location() {
            tracing::error!(
                thread = thread_name,
                file = loc.file(),
                line = loc.line(),
                column = loc.column(),
                panic = payload,
                %backtrace,
                "Unhandled panic captured"
            );
        } else {
            tracing::error!(
                thread = thread_name,
                panic = payload,
                %backtrace,
                "Unhandled panic captured (unknown location)"
            );
        }
    }));
}
