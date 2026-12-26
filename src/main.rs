#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod anim;
pub mod config;
pub mod notch;
pub mod shell;
pub mod spotlight;
pub mod win32;

use std::backtrace::Backtrace;
use std::fs::OpenOptions;
use std::process::ExitCode;
use std::sync::Mutex;

use tracing_subscriber::Layer;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const LOG_FILE_PATH: &str = "lyco-shell.log";

fn main() -> ExitCode {
    init_logging();
    install_panic_hook();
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

    if let Err(err) = run_result {
        tracing::error!(error = %err, "lyco-shell exited with runtime error");
        return ExitCode::FAILURE;
    }

    tracing::info!("lyco-shell exited cleanly");
    ExitCode::SUCCESS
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
        // Emergency cleanup: always restore native Windows Taskbar if hidden and remove tray icon.
        win32::dock::emergency_restore_windows_taskbar();
        win32::tray::emergency_remove_tray_icon();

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
