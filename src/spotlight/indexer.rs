use std::collections::HashSet;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::core::PCWSTR;

use crate::config::SpotlightConfig;

const MAX_INDEX_DEPTH: usize = 5;
const SECONDARY_DRIVE_MAX_DEPTH: usize = 2;
const MAX_INDEX_ENTRIES: usize = 25_000;
const MAX_ENTRIES_PER_ROOT: usize = 4_000;
const REFRESH_INTERVAL: Duration = Duration::from_secs(120);
const MIN_ON_DEMAND_REFRESH_GAP: Duration = Duration::from_secs(10);
const STOP_POLL_SLICE: Duration = Duration::from_millis(250);
const DRIVE_FIXED: u32 = 3;

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "$recycle.bin",
    "appdata",
    ".svn",
    ".hg",
    "__pycache__",
    "system volume information",
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "windowsapps",
    "wpSystem",
    "steamlibrary",
    "xboxgames",
    "recovery",
    "perflogs",
    "msocache",
];

const DEFAULT_USER_SUBDIRS: &[&str] = &[
    "Downloads",
    "Desktop",
    "Documents",
    "Pictures",
    "Music",
    "Videos",
];

/// Category of a Spotlight search entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    App,
    File,
    Folder,
    Calc,
    Command,
}

/// Single indexed item stored in memory for fast Spotlight queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub title: String,
    pub path: String,
    pub kind: EntryKind,
    pub lower_title: String,
    pub parent_dir: String,
}

/// Background file and application indexer for Spotlight.
/// Never blocks the UI thread; refreshes periodically and shuts down cleanly on `Drop`.
pub struct SpotlightIndexer {
    entries: Arc<RwLock<Vec<IndexEntry>>>,
    stop_flag: Arc<AtomicBool>,
    refresh_requested: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl SpotlightIndexer {
    pub fn start(cfg: &SpotlightConfig) -> Self {
        let entries = Arc::new(RwLock::new(Vec::new()));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let refresh_requested = Arc::new(AtomicBool::new(false));

        let entries_bg = Arc::clone(&entries);
        let stop_bg = Arc::clone(&stop_flag);
        let refresh_bg = Arc::clone(&refresh_requested);
        let search_paths = cfg.search_paths.clone();
        let include_hidden = cfg.include_hidden;

        let worker = thread::Builder::new()
            .name("lyco-spotlight-indexer".to_owned())
            .spawn(move || {
                run_indexer_loop(
                    &entries_bg,
                    &stop_bg,
                    &refresh_bg,
                    &search_paths,
                    include_hidden,
                );
            })
            .ok();

        if worker.is_none() {
            tracing::warn!("Failed to spawn lyco-spotlight-indexer background thread");
        }

        Self {
            entries,
            stop_flag,
            refresh_requested,
            worker,
        }
    }

    /// Requests a lightweight background re-index when Spotlight is opened so newly
    /// downloaded files appear promptly without restarting `lyco-shell`.
    pub fn request_refresh_if_stale(&self) {
        self.refresh_requested.store(true, Ordering::Release);
    }

    /// Non-blocking snapshot of currently indexed entries (`try_read`).
    /// Returns `None` if the background indexer is currently swapping the `Vec`, allowing
    /// the UI thread to keep displaying its previous cached results without blocking.
    pub fn try_snapshot(&self) -> Option<Vec<IndexEntry>> {
        match self.entries.try_read() {
            Ok(guard) => Some(guard.clone()),
            Err(std::sync::TryLockError::WouldBlock) => None,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner().clone()),
        }
    }

    pub fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SpotlightIndexer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_indexer_loop(
    entries: &Arc<RwLock<Vec<IndexEntry>>>,
    stop_flag: &Arc<AtomicBool>,
    refresh_requested: &Arc<AtomicBool>,
    configured_paths: &[String],
    include_hidden: bool,
) {
    loop {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        refresh_requested.store(false, Ordering::Release);

        let start = Instant::now();
        let fresh = build_index(stop_flag, configured_paths, include_hidden);
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }

        let count = fresh.len();
        match entries.write() {
            Ok(mut guard) => *guard = fresh,
            Err(poisoned) => *poisoned.into_inner() = fresh,
        }

        tracing::debug!(
            indexed_entries = count,
            elapsed_ms = format_args!("{:.1}", start.elapsed().as_secs_f64() * 1000.0),
            "Spotlight background index refreshed"
        );

        let sleep_start = Instant::now();
        while sleep_start.elapsed() < REFRESH_INTERVAL {
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }
            if sleep_start.elapsed() >= MIN_ON_DEMAND_REFRESH_GAP
                && refresh_requested.swap(false, Ordering::AcqRel)
            {
                break;
            }
            thread::sleep(STOP_POLL_SLICE);
        }
    }
}

/// Discovers mounted secondary fixed local drives (`D:\`..`Z:\`) via `GetDriveTypeW`
/// so project folders on non-`C:` drives (e.g. `E:\All About Project\lyco-shell`)
/// are indexed at shallow depth without touching removable or network drives.
fn resolve_secondary_fixed_drive_roots() -> Vec<PathBuf> {
    let mut drives = Vec::new();
    for letter in b'D'..=b'Z' {
        let root_str = format!("{}:\\", letter as char);
        let mut wide: Vec<u16> = root_str.encode_utf16().collect();
        wide.push(0);
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if drive_type == DRIVE_FIXED {
            let p = PathBuf::from(&root_str);
            if p.is_dir() {
                drives.push(p);
            }
        }
    }
    drives
}

/// Resolves the list of user/configured file search roots.
pub fn resolve_file_search_roots(configured_paths: &[String]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();

    if configured_paths.is_empty() {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let base = PathBuf::from(profile);
            for sub in DEFAULT_USER_SUBDIRS {
                let candidate = base.join(sub);
                if candidate.is_dir() {
                    let key = candidate.to_string_lossy().to_ascii_lowercase();
                    if seen.insert(key) {
                        roots.push(candidate);
                    }
                }
            }
        }
    } else {
        for raw in configured_paths {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = PathBuf::from(trimmed);
            if p.is_dir() {
                let key = p.to_string_lossy().to_ascii_lowercase();
                if seen.insert(key) {
                    roots.push(p);
                }
            }
        }
    }

    roots
}

fn resolve_start_menu_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(prog_data) = std::env::var("ProgramData") {
        let p = PathBuf::from(prog_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        if p.is_dir() {
            roots.push(p);
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let p = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        if p.is_dir() {
            roots.push(p);
        }
    }
    roots
}

fn build_index(
    stop_flag: &AtomicBool,
    configured_paths: &[String],
    include_hidden: bool,
) -> Vec<IndexEntry> {
    let mut results = Vec::with_capacity(1024);
    let mut seen_apps: HashSet<String> = HashSet::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    // 1. Index Start Menu applications (.lnk, .exe, .url)
    for root in resolve_start_menu_roots() {
        if stop_flag.load(Ordering::Relaxed) {
            return results;
        }
        walk_apps(&root, 0, stop_flag, &mut seen_apps, &mut results);
    }

    // 2. Index user/configured files and folders (with per-root quota so no single folder
    //    like `Documents` can starve `Downloads` or later roots).
    for root in resolve_file_search_roots(configured_paths) {
        if stop_flag.load(Ordering::Relaxed) || results.len() >= MAX_INDEX_ENTRIES {
            return results;
        }
        let root_limit = (results.len() + MAX_ENTRIES_PER_ROOT).min(MAX_INDEX_ENTRIES);
        walk_files(
            &root,
            0,
            MAX_INDEX_DEPTH,
            root_limit,
            include_hidden,
            stop_flag,
            &mut seen_paths,
            &mut results,
        );
    }

    // 3. When using default roots (`configured_paths` empty), also shallow-index secondary
    //    fixed drives (`D:\..=Z:\`, depth <= 2) so project folders like `E:\All About Project\lyco-shell`
    //    are found cleanly without bloating memory.
    if configured_paths.is_empty() {
        for drive_root in resolve_secondary_fixed_drive_roots() {
            if stop_flag.load(Ordering::Relaxed) || results.len() >= MAX_INDEX_ENTRIES {
                return results;
            }
            let root_limit = (results.len() + MAX_ENTRIES_PER_ROOT).min(MAX_INDEX_ENTRIES);
            walk_files(
                &drive_root,
                0,
                SECONDARY_DRIVE_MAX_DEPTH,
                root_limit,
                include_hidden,
                stop_flag,
                &mut seen_paths,
                &mut results,
            );
        }
    }

    results
}

fn walk_apps(
    dir: &Path,
    depth: usize,
    stop_flag: &AtomicBool,
    seen_apps: &mut HashSet<String>,
    out: &mut Vec<IndexEntry>,
) {
    if depth > MAX_INDEX_DEPTH
        || stop_flag.load(Ordering::Relaxed)
        || out.len() >= MAX_INDEX_ENTRIES
    {
        return;
    }

    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for entry_res in read_dir {
        if stop_flag.load(Ordering::Relaxed) || out.len() >= MAX_INDEX_ENTRIES {
            return;
        }
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };

        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk_apps(&path, depth + 1, stop_flag, seen_apps, out);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("lnk")
            && !ext.eq_ignore_ascii_case("exe")
            && !ext.eq_ignore_ascii_case("url")
        {
            continue;
        }

        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let title = stem.trim();
        if title.is_empty() {
            continue;
        }
        let lower_title = title.to_lowercase();
        if lower_title.starts_with("uninstall ") || lower_title.ends_with(" uninstall") {
            continue;
        }
        if !seen_apps.insert(lower_title.clone()) {
            continue;
        }

        let parent_dir = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        out.push(IndexEntry {
            title: title.to_owned(),
            path: path.to_string_lossy().into_owned(),
            kind: EntryKind::App,
            lower_title,
            parent_dir,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_files(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    max_entries: usize,
    include_hidden: bool,
    stop_flag: &AtomicBool,
    seen_paths: &mut HashSet<String>,
    out: &mut Vec<IndexEntry>,
) {
    if depth > max_depth
        || stop_flag.load(Ordering::Relaxed)
        || out.len() >= max_entries
    {
        return;
    }

    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for entry_res in read_dir {
        if stop_flag.load(Ordering::Relaxed) || out.len() >= max_entries {
            return;
        }
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }

        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }

        if !include_hidden {
            if name.starts_with('.') {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                let attrs = meta.file_attributes();
                if (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0 {
                    continue;
                }
            }
        }

        let lower_name = name.to_lowercase();
        if file_type.is_dir() && should_skip_dir(&lower_name) {
            continue;
        }

        let path_str = path.to_string_lossy().into_owned();
        let path_key = path_str.to_ascii_lowercase();
        if !seen_paths.insert(path_key) {
            continue;
        }

        let parent_dir = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        if file_type.is_dir() {
            out.push(IndexEntry {
                title: name.to_owned(),
                path: path_str,
                kind: EntryKind::Folder,
                lower_title: lower_name,
                parent_dir,
            });
            walk_files(
                &path,
                depth + 1,
                max_depth,
                max_entries,
                include_hidden,
                stop_flag,
                seen_paths,
                out,
            );
        } else if file_type.is_file() {
            out.push(IndexEntry {
                title: name.to_owned(),
                path: path_str,
                kind: EntryKind::File,
                lower_title: lower_name,
                parent_dir,
            });
        }
    }
}

fn should_skip_dir(lower_name: &str) -> bool {
    SKIP_DIRS.iter().any(|skip| *skip == lower_name)
}
