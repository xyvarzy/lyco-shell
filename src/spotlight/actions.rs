use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MF_STRING, SW_SHOWNORMAL, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenu,
};
use windows::core::{PCWSTR, w};

use crate::spotlight::indexer::{EntryKind, IndexEntry};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;

const IDM_OPEN: usize = 1001;
const IDM_OPEN_FOLDER: usize = 1002;
const IDM_COPY: usize = 1003;

/// Result of displaying the native right-click context menu on a Spotlight result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuOutcome {
    Executed,
    Dismissed,
}

/// Executes the primary action (`Enter` or left-click) for a Spotlight entry.
pub fn execute_entry(entry: &IndexEntry) -> bool {
    match entry.kind {
        EntryKind::App | EntryKind::File | EntryKind::Folder => shell_open(&entry.path, None),
        EntryKind::Calc => copy_text_to_clipboard(&entry.path),
        EntryKind::Command => execute_command(&entry.path),
    }
}

/// Opens Windows Explorer and selects `path` (`explorer.exe /select,"<path>"`).
pub fn open_containing_folder(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let params = format!("/select,\"{trimmed}\"");
    shell_open("explorer.exe", Some(&params))
}

/// Displays a native Win32 popup context menu (`Open`, optional `Open containing folder`,
/// and `Copy path` / `Copy`) at `(screen_x, screen_y)` and executes the chosen command.
pub fn show_item_context_menu(
    owner_hwnd: HWND,
    entry: &IndexEntry,
    screen_x: i32,
    screen_y: i32,
) -> ContextMenuOutcome {
    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        return ContextMenuOutcome::Dismissed;
    };

    let has_filesystem_path = matches!(
        entry.kind,
        EntryKind::App | EntryKind::File | EntryKind::Folder
    );

    unsafe {
        let _ = AppendMenuW(hmenu, MF_STRING, IDM_OPEN, w!("Open"));
        if has_filesystem_path {
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                IDM_OPEN_FOLDER,
                w!("Open containing folder"),
            );
        }
        let copy_label = if entry.kind == EntryKind::Calc {
            w!("Copy")
        } else {
            w!("Copy path")
        };
        let _ = AppendMenuW(hmenu, MF_STRING, IDM_COPY, copy_label);
    }

    let flags = TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON;
    let chosen = unsafe { TrackPopupMenu(hmenu, flags, screen_x, screen_y, Some(0), owner_hwnd, None) };
    unsafe {
        let _ = DestroyMenu(hmenu);
    }

    let cmd = chosen.0 as usize;
    match cmd {
        IDM_OPEN => {
            let _ = execute_entry(entry);
            ContextMenuOutcome::Executed
        }
        IDM_OPEN_FOLDER if has_filesystem_path => {
            let _ = open_containing_folder(&entry.path);
            ContextMenuOutcome::Executed
        }
        IDM_COPY => {
            let text_to_copy = entry
                .path
                .strip_prefix("web:")
                .unwrap_or(&entry.path);
            let _ = copy_text_to_clipboard(text_to_copy);
            ContextMenuOutcome::Executed
        }
        _ => ContextMenuOutcome::Dismissed,
    }
}

fn execute_command(action_id: &str) -> bool {
    if let Some(url) = action_id.strip_prefix("web:") {
        return shell_open(url, None);
    }

    match action_id {
        "cmd:lock" => spawn_hidden("rundll32.exe", &["user32.dll,LockWorkStation"]),
        "cmd:sleep" => spawn_hidden("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
        "cmd:restart" => spawn_hidden("shutdown.exe", &["/r", "/t", "0"]),
        "cmd:shutdown" => spawn_hidden("shutdown.exe", &["/s", "/t", "0"]),
        _ => false,
    }
}

fn spawn_hidden(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}

fn shell_open(target: &str, params: Option<&str>) -> bool {
    let target_w = to_wide_null(target);
    let params_w = params.map(to_wide_null);
    let params_ptr = params_w
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));

    // SAFETY: Null-terminated UTF-16 buffers remain alive for the entire `ShellExecuteW` call.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target_w.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

fn to_wide_null(s: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    wide
}

/// Copies UTF-8 text into the native Win32 clipboard (`CF_UNICODETEXT`) without panicking.
pub fn copy_text_to_clipboard(text: &str) -> bool {
    windows::core::link!("user32.dll" "system" fn OpenClipboard(hwnd_new_owner: HWND) -> i32);
    windows::core::link!("user32.dll" "system" fn EmptyClipboard() -> i32);
    windows::core::link!("user32.dll" "system" fn SetClipboardData(uformat: u32, hmem: *mut c_void) -> *mut c_void);
    windows::core::link!("user32.dll" "system" fn CloseClipboard() -> i32);
    windows::core::link!("kernel32.dll" "system" fn GlobalAlloc(uflags: u32, dwbytes: usize) -> *mut c_void);
    windows::core::link!("kernel32.dll" "system" fn GlobalLock(hmem: *mut c_void) -> *mut c_void);
    windows::core::link!("kernel32.dll" "system" fn GlobalUnlock(hmem: *mut c_void) -> i32);
    windows::core::link!("kernel32.dll" "system" fn GlobalFree(hmem: *mut c_void) -> *mut c_void);

    let wide = to_wide_null(text);
    let Some(byte_len) = wide.len().checked_mul(std::mem::size_of::<u16>()) else {
        return false;
    };

    unsafe {
        if OpenClipboard(HWND::default()) == 0 {
            return false;
        }
        if EmptyClipboard() == 0 {
            let _ = CloseClipboard();
            return false;
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        let dst = GlobalLock(hmem);
        if dst.is_null() {
            let _ = GlobalFree(hmem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), dst.cast::<u8>(), byte_len);
        let _ = GlobalUnlock(hmem);

        let set_res = SetClipboardData(CF_UNICODETEXT, hmem);
        let _ = CloseClipboard();
        if set_res.is_null() {
            let _ = GlobalFree(hmem);
            return false;
        }
        true
    }
}
