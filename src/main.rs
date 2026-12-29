#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod anim;
pub mod config;
pub mod notch;
pub mod shell;
pub mod spotlight;
pub mod win32;

use std::backtrace::Backtrace;
use std::fs::OpenOptions;
use std::os::windows::process::CommandExt;
use std::process::{Command, ExitCode};
use std::sync::Mutex;

use tracing_subscriber::Layer;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, OpenProcess, PROCESS_SYNCHRONIZE,
    WaitForSingleObject,
};

const LOG_FILE_PATH: &str = "lyco-shell.log";
const WAIT_PID_FLAG: &str = "--wait-pid";
const WAIT_PID_TIMEOUT_MS: u32 = 5_000;

fn main() -> ExitCode {
    init_logging();
    install_panic_hook();
    wait_for_parent_pid_from_args();
    win32::enable_per_monitor_dpi_v2();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        cwd = ?std::env::current_dir().ok(),
        log_file = LOG_FILE_PATH,
        "Starting lyco-shell (Milestone 5 Phase 1 - Intellihide Floating Bottom Dock)"
    );
    if win32::enum_windows::window_diagnostics_enabled() {
        tracing::info!("WINDOW_DIAGNOSTICS_ENABLED=true");
    } else {
        tracing::info!("WINDOW_DIAGNOSTICS_ENABLED=false");
    }

    let mut app = match shell::ShellApp::init() {
        Ok(app) => app,
        Err(err) => {
            tracing::error!(error = %err, "Failed to initialize lyco-shell");
            return ExitCode::FAILURE;
        }
    };

    let (startup_cfg, _) = config::AppConfig::load_or_create();
    let mut notch_ctrl = if startup_cfg.notch.enabled {
        match win32::gpu_context::SharedGpuContext::new() {
            Ok(gpu) => match notch::NotchController::new(notch::NotchInitContext {
                gpu: Some(gpu),
                config: startup_cfg.notch,
                spotlight: startup_cfg.spotlight,
            }) {
                Ok(ctrl) => Some(ctrl),
                Err(err) => {
                    tracing::error!(error = %err, "Failed to initialize lyco-notch; continuing without notch");
                    None
                }
            },
            Err(err) => {
                tracing::error!(error = %err, "Failed to create GPU context for lyco-notch; continuing without notch");
                None
            }
        }
    } else {
        None
    };

    let run_result = app.run();

    if let Some(ref mut ctrl) = notch_ctrl {
        ctrl.shutdown();
    }
    drop(notch_ctrl);
    drop(app);

    if let Err(err) = run_result {
        tracing::error!(error = %err, "lyco-shell exited with runtime error");
        return ExitCode::FAILURE;
    }

    if shell::take_restart_requested() {
        spawn_restart_process();
    }

    tracing::info!("lyco-shell exited cleanly");
    ExitCode::SUCCESS
}

/// If launched with `--wait-pid <PID>` during a manual restart, waits briefly for the
/// previous instance to finish exiting and releasing OS resources before initializing.
fn wait_for_parent_pid_from_args() {
    let mut args = std::env::args().skip(1);
    let mut target_pid: Option<u32> = None;
    while let Some(arg) = args.next() {
        if arg == WAIT_PID_FLAG {
            if let Some(val) = args.next() {
                target_pid = val.parse::<u32>().ok().filter(|&pid| pid != 0);
            }
            break;
        }
    }
    let Some(pid) = target_pid else {
        return;
    };
    if pid == std::process::id() {
        return;
    }
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) if !handle.is_invalid() => {
            tracing::info!(prev_pid = pid, "Waiting for previous lyco-shell instance to exit");
            let _ = unsafe { WaitForSingleObject(handle, WAIT_PID_TIMEOUT_MS) };
            let _ = unsafe { CloseHandle(handle) };
        }
        _ => {
            tracing::debug!(prev_pid = pid, "Previous lyco-shell instance already exited");
        }
    }
}

/// Spawns a detached replacement instance of the current `lyco-shell` executable with
/// `--wait-pid <current_pid>` so it starts independently without a console window.
fn spawn_restart_process() {
    let exe_path = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            tracing::error!(error = %err, "Failed to resolve current_exe() for restart");
            return;
        }
    };
    let pid_arg = std::process::id().to_string();
    let flags = DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0;
    match Command::new(&exe_path)
        .args([WAIT_PID_FLAG, &pid_arg])
        .creation_flags(flags)
        .spawn()
    {
        Ok(child) => {
            tracing::info!(
                exe = %exe_path.display(),
                child_pid = child.id(),
                prev_pid = %pid_arg,
                "Spawned restarted lyco-shell process"
            );
        }
        Err(err) => {
            tracing::error!(
                exe = %exe_path.display(),
                error = %err,
                "Failed to spawn restarted lyco-shell process"
            );
        }
    }
}

/// Initializes `tracing-subscriber` outputting to both `stderr` and `lyco-shell.log`
/// (with ANSI escape sequences strictly disabled in the file layer).
fn init_logging() {
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(true)
        .with_filter(LevelFilter::INFO);

    let file_layer = match OpenOptions::new()
        .create(true)
        .append(true)
        .open(LOG_FILE_PATH)
    {
        Ok(file) => Some(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(Mutex::new(file))
                .with_target(true)
                .with_filter(LevelFilter::DEBUG),
        ),
        Err(err) => {
            eprintln!("lyco-shell: failed to open `{LOG_FILE_PATH}` for logging: {err}");
            None
        }
    };

    tracing_subscriber::registry()
        .with(stderr_layer)
        .with(file_layer)
        .init();
}

/// Installs a panic hook that records any panic payload, source location, thread name,
/// and backtrace through `tracing` so crashes are persisted in `lyco-shell.log`.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|panic_info| {
        let caught_ffi = win32::is_inside_caught_ffi();
        if !caught_ffi {
            // Fatal uncaught panic: restore native Windows Taskbar and remove tray icon.
            win32::dock::emergency_restore_windows_taskbar();
            win32::tray::emergency_remove_tray_icon();
        }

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
            win32::write_panic_diagnostic(&format!(
                "panic (caught_ffi={caught_ffi}) on thread '{thread_name}' at {}:{}:{}: {payload}",
                loc.file(),
                loc.line(),
                loc.column()
            ));
            tracing::error!(
                thread = thread_name,
                caught_ffi,
                file = loc.file(),
                line = loc.line(),
                column = loc.column(),
                panic = payload,
                %backtrace,
                "Panic captured"
            );
        } else {
            win32::write_panic_diagnostic(&format!(
                "panic (caught_ffi={caught_ffi}) on thread '{thread_name}': {payload}"
            ));
            tracing::error!(
                thread = thread_name,
                panic = payload,
                %backtrace,
                "Unhandled panic captured (unknown location)"
            );
        }
    }));
}
