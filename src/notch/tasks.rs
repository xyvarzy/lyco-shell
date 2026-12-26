use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{self, SyncSender};
use std::thread;

use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

/// Curated high-contrast accent colors for local task dots and badges.
pub const TASK_COLOR_PALETTE: [&str; 5] = [
    "#30D158", // Green
    "#0A84FF", // Blue
    "#FF9F0A", // Amber
    "#BF5AF2", // Purple
    "#FF453A", // Red
];

/// Fixed Google Calendar `.ics` indicator color (`#60A5FA` sky blue) for non-urgent calendar dots.
pub const ICS_DEFAULT_COLOR_HEX: &str = "#60A5FA";

/// Amber phase accent (`#F59E0B`) for `H-7` through `H-4`.
pub const URGENCY_AMBER_HEX: &str = "#F59E0B";
pub const URGENCY_AMBER_RGB: [f32; 3] = [245.0 / 255.0, 158.0 / 255.0, 11.0 / 255.0];

/// Red phase accent (`#EF4444`) for `<= H-3` (`H-3..H-0` and overdue).
pub const URGENCY_RED_HEX: &str = "#EF4444";
pub const URGENCY_RED_RGB: [f32; 3] = [239.0 / 255.0, 68.0 / 255.0, 68.0 / 255.0];

/// Minimum anti-spam cooldown (10 minutes = 600 seconds) between automatic Urgency Peek triggers.
pub const URGENCY_COOLDOWN_SECS: u64 = 10 * 60;

/// Retention window (days) before stale `completed_ics_uids` entries are pruned automatically.
const COMPLETED_ICS_RETENTION_DAYS: i64 = 30;

/// Fixed WIB (`Asia/Jakarta`, `UTC+07:00`) offset in minutes east of UTC.
pub const WIB_OFFSET_MINUTES: i32 = 7 * 60;

/// Exact date and time in WIB (`UTC+07:00`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WibDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl WibDateTime {
    pub fn ymd(self) -> (i32, u32, u32) {
        (self.year, self.month, self.day)
    }

    pub fn date_iso(self) -> String {
        format_ymd(self.year, self.month, self.day)
    }
}

/// Visual urgency tier derived from remaining WIB days (`H-x`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum UrgencyPhase {
    #[default]
    None,
    /// `H-7` through `H-4` (`#F59E0B`).
    Amber,
    /// `<= H-3`, including `H-1`, `H-0`, and overdue (`#EF4444`).
    Red,
}

impl UrgencyPhase {
    pub const fn from_days_until(days_until: i64) -> Self {
        if days_until <= 3 {
            Self::Red
        } else if days_until <= 7 {
            Self::Amber
        } else {
            Self::None
        }
    }

    pub const fn rgb(self) -> [f32; 3] {
        match self {
            Self::Red => URGENCY_RED_RGB,
            Self::Amber => URGENCY_AMBER_RGB,
            Self::None => [96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0],
        }
    }

    pub const fn hex(self) -> &'static str {
        match self {
            Self::Red => URGENCY_RED_HEX,
            Self::Amber => URGENCY_AMBER_HEX,
            Self::None => ICS_DEFAULT_COLOR_HEX,
        }
    }
}

/// Formats `days_until` (`H-x`) as `"H-3"`, `"H-1"`, `"H-0"`, or `"H+2"` when overdue.
pub fn format_hx_badge(days_until: i64) -> String {
    if days_until >= 0 {
        format!("H-{days_until}")
    } else {
        format!("H+{}", days_until.saturating_neg())
    }
}

/// Calendar display granularity inside Slide 2 (`NotchSlide::Tasks`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CalendarViewMode {
    Week,
    #[default]
    Month,
}

/// Single day cell in the `Week` or `Month` calendar grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarCell {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub in_current_month: bool,
}

/// Single persistent local To-Do item stored in `tasks.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskItem {
    pub id: u64,
    pub title: String,
    /// Optional ISO date string `"YYYY-MM-DD"` (empty string `""` when undated).
    pub due_date: String,
    /// Hex RGB color string (e.g. `"#30D158"`).
    pub color_hex: String,
    /// Completion flag (persisted as `"completed"` in JSON; reads legacy `"done"` as fallback).
    pub done: bool,
    /// Optional execution time range (e.g. `"09:00-10:00"`).
    pub time_range: Option<String>,
}

/// Single expanded occurrence from the read-only Google Calendar `.ics` feed, already normalized to WIB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcsEventInstance {
    /// Stable completion key (`"{uid}|{due_date_wib}"` or `"{uid}|{dtstart_key}"`).
    pub completion_key: String,
    pub uid: String,
    pub title: String,
    /// WIB ISO date `"YYYY-MM-DD"`.
    pub due_date: String,
    /// Optional WIB display time (`"13:00"` or `"13:00-14:30"`; `None` for all-day events).
    pub time_range: Option<String>,
    /// Sort key in minutes since midnight WIB (`0` for all-day).
    pub start_minute_wib: u16,
}

/// Identifies a row in the unified Todo + `.ics` timeline or Urgency Peek Banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgendaItemKey {
    Local(u64),
    Ics(String),
}

/// Unified row merging local Todo items and read-only `.ics` occurrences into one timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgendaItem {
    pub key: AgendaItemKey,
    pub title: String,
    /// `"YYYY-MM-DD"` or `""` when undated.
    pub due_date: String,
    pub time_range: Option<String>,
    pub days_until: Option<i64>,
    pub phase: UrgencyPhase,
    pub color_hex: String,
    pub completed: bool,
    pub is_ics: bool,
    pub start_minute_wib: u16,
}

impl AgendaItem {
    pub fn hx_label(&self) -> Option<String> {
        self.days_until.map(format_hx_badge)
    }
}

/// Anti-backlog daily WIB slot state (`12:00` and `18:00` WIB) persisted per `"YYYY-MM-DD"`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DailySlotSchedule {
    pub date_wib: String,
    pub slot_12_done: bool,
    pub slot_18_done: bool,
}

impl DailySlotSchedule {
    const SLOT_12_MINS: u32 = 12 * 60;
    const SLOT_18_MINS: u32 = 18 * 60;
    const COOLDOWN_WINDOW_MINS: u32 = 10;

    fn sync_date(&mut self, wib_date: &str) -> bool {
        if self.date_wib != wib_date {
            self.date_wib = wib_date.to_owned();
            self.slot_12_done = false;
            self.slot_18_done = false;
            true
        } else {
            false
        }
    }

    /// Evaluates startup or wake-from-sleep trigger rules:
    /// - Marks any slot whose WIB time has already passed today as `done/skipped` (anti-backlog).
    /// - Respects the 10-minute cooldown (`in_cooldown`); if triggering within 10 minutes before
    ///   an upcoming `12:00` or `18:00` slot, marks that slot `done` immediately to prevent spam.
    /// Returns `(should_trigger_peek, schedule_mutated)`.
    pub fn on_startup_or_wake(
        &mut self,
        wib_date: &str,
        wib_hour: u32,
        wib_minute: u32,
        in_cooldown: bool,
    ) -> (bool, bool) {
        let mut dirty = self.sync_date(wib_date);
        let now_mins = wib_hour.saturating_mul(60).saturating_add(wib_minute);

        // Anti-backlog: skip all daily slots whose scheduled WIB hour has already passed.
        if now_mins >= Self::SLOT_12_MINS && !self.slot_12_done {
            self.slot_12_done = true;
            dirty = true;
        }
        if now_mins >= Self::SLOT_18_MINS && !self.slot_18_done {
            self.slot_18_done = true;
            dirty = true;
        }

        if in_cooldown {
            return (false, dirty);
        }

        // Near-slot absorption: if startup/wake fires within 10 minutes before 12:00 or 18:00,
        // mark that upcoming slot as completed so it will not re-fire inside the cooldown window.
        if !self.slot_12_done
            && now_mins < Self::SLOT_12_MINS
            && Self::SLOT_12_MINS - now_mins <= Self::COOLDOWN_WINDOW_MINS
        {
            self.slot_12_done = true;
            dirty = true;
        }
        if !self.slot_18_done
            && now_mins < Self::SLOT_18_MINS
            && Self::SLOT_18_MINS - now_mins <= Self::COOLDOWN_WINDOW_MINS
        {
            self.slot_18_done = true;
            dirty = true;
        }

        (true, dirty)
    }

    /// Evaluates daily WIB `12:00` and `18:00` slot crossings during normal runtime.
    /// If crossed during an active 10-minute cooldown, marks the slot completed without triggering.
    /// Returns `(should_trigger_peek, schedule_mutated)`.
    pub fn on_clock_tick(
        &mut self,
        wib_date: &str,
        wib_hour: u32,
        wib_minute: u32,
        in_cooldown: bool,
    ) -> (bool, bool) {
        let mut dirty = self.sync_date(wib_date);
        let now_mins = wib_hour.saturating_mul(60).saturating_add(wib_minute);

        if now_mins >= Self::SLOT_18_MINS && !self.slot_18_done {
            if !self.slot_12_done {
                self.slot_12_done = true;
            }
            self.slot_18_done = true;
            dirty = true;
            return (!in_cooldown, dirty);
        }

        if now_mins >= Self::SLOT_12_MINS && !self.slot_12_done {
            self.slot_12_done = true;
            dirty = true;
            return (!in_cooldown, dirty);
        }

        (false, dirty)
    }
}

/// Persistent To-Do & `.ics` completion store backed by `%APPDATA%\lyco-shell\tasks.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskStore {
    pub items: Vec<TaskItem>,
    pub completed_ics_uids: Vec<String>,
    pub schedule: DailySlotSchedule,
    next_id: u64,
}

impl TaskStore {
    pub fn load() -> Self {
        let Some(path) = tasks_json_path() else {
            return Self {
                items: Vec::new(),
                completed_ics_uids: Vec::new(),
                schedule: DailySlotSchedule::default(),
                next_id: 1,
            };
        };
        let Ok(contents) = fs::read_to_string(&path) else {
            return Self {
                items: Vec::new(),
                completed_ics_uids: Vec::new(),
                schedule: DailySlotSchedule::default(),
                next_id: 1,
            };
        };
        let mut store = parse_task_store_json(&contents);
        let today = today_wib_ymd();
        if store.prune_old_completed_ics(today) {
            store.save();
        }
        store
    }

    /// Dispatches a serialized snapshot of `tasks.json` to a background writer thread so the
    /// Win32 UI thread never blocks on disk I/O.
    pub fn save(&self) {
        let Some(path) = tasks_json_path() else {
            return;
        };
        let payload = serialize_task_store_json(self);
        dispatch_async_file_write(path, payload);
    }

    /// Synchronously flushes `tasks.json` to disk (used during shutdown/restart).
    pub fn save_sync(&self) {
        let Some(path) = tasks_json_path() else {
            return;
        };
        let payload = serialize_task_store_json(self);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(err) = fs::write(&path, payload) {
            tracing::warn!(error = %err, path = %path.display(), "Failed to flush tasks.json on shutdown");
        }
    }

    pub fn add_task(&mut self, title: String, due_date: String, color_hex: String) -> Option<u64> {
        let clean_title = title.trim();
        if clean_title.is_empty() {
            return None;
        }
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        let color = if color_hex.starts_with('#') && color_hex.len() == 7 {
            color_hex
        } else {
            TASK_COLOR_PALETTE[0].to_owned()
        };
        let clean_due = due_date.trim().to_owned();
        self.items.push(TaskItem {
            id,
            title: clean_title.to_owned(),
            due_date: clean_due,
            color_hex: color,
            done: false,
            time_range: None,
        });
        self.save();
        Some(id)
    }

    pub fn toggle_done(&mut self, id: u64) -> bool {
        if let Some(item) = self.items.iter_mut().find(|t| t.id == id) {
            item.done = !item.done;
            self.save();
            true
        } else {
            false
        }
    }

    pub fn set_local_completed(&mut self, id: u64, completed: bool) -> bool {
        if let Some(item) = self.items.iter_mut().find(|t| t.id == id) {
            if item.done != completed {
                item.done = completed;
                self.save();
                return true;
            }
        }
        false
    }

    pub fn is_ics_completed(&self, completion_key: &str, raw_uid: &str) -> bool {
        self.completed_ics_uids
            .iter()
            .any(|k| k == completion_key || k == raw_uid)
    }

    /// Marks an `.ics` occurrence (`"{uid}|{YYYY-MM-DD}"`) as locally completed, immediately
    /// removing it from the Urgency Peek Banner and collapsed urgency count badge.
    pub fn mark_ics_completed(&mut self, completion_key: &str) -> bool {
        let trimmed = completion_key.trim();
        if trimmed.is_empty() || self.completed_ics_uids.iter().any(|k| k == trimmed) {
            return false;
        }
        self.completed_ics_uids.push(trimmed.to_owned());
        self.prune_old_completed_ics(today_wib_ymd());
        self.save();
        true
    }

    /// Periodically removes `completed_ics_uids` entries whose embedded `YYYY-MM-DD` date is more
    /// than `COMPLETED_ICS_RETENTION_DAYS` (30 days) behind `today_wib`.
    pub fn prune_old_completed_ics(&mut self, today_wib: (i32, u32, u32)) -> bool {
        let before = self.completed_ics_uids.len();
        self.completed_ics_uids.retain(|entry| {
            let Some((_, date_part)) = entry.rsplit_once('|') else {
                return true;
            };
            match days_until_wib(date_part, today_wib) {
                Some(diff) => diff >= -COMPLETED_ICS_RETENTION_DAYS,
                None => true,
            }
        });
        self.completed_ics_uids.len() != before
    }

    pub fn remove_task(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|t| t.id != id);
        if self.items.len() != before {
            self.save();
            true
        } else {
            false
        }
    }

    pub fn done_count(&self) -> usize {
        self.items.iter().filter(|t| t.done).count()
    }

    pub fn total_count(&self) -> usize {
        self.items.len()
    }

    pub fn tasks_for_date(&self, date_iso: &str) -> Vec<&TaskItem> {
        self.items
            .iter()
            .filter(|t| t.due_date == date_iso)
            .collect()
    }

    /// Returns up to 3 distinct hex color strings for local tasks and active `.ics` events on `date_iso`.
    pub fn colors_for_date_with_ics<'a>(
        &'a self,
        date_iso: &str,
        ics_events: &[IcsEventInstance],
        today_wib: (i32, u32, u32),
    ) -> Vec<&'a str> {
        let mut colors: Vec<&'a str> = Vec::new();
        for item in &self.items {
            if item.due_date == date_iso {
                let c = item.color_hex.as_str();
                if !colors.contains(&c) {
                    colors.push(c);
                    if colors.len() >= 3 {
                        return colors;
                    }
                }
            }
        }
        for ev in ics_events {
            if ev.due_date == date_iso && !self.is_ics_completed(&ev.completion_key, &ev.uid) {
                let phase_color = days_until_wib(&ev.due_date, today_wib)
                    .map(UrgencyPhase::from_days_until)
                    .unwrap_or(UrgencyPhase::None)
                    .hex();
                if !colors.contains(&phase_color) {
                    colors.push(phase_color);
                    if colors.len() >= 3 {
                        break;
                    }
                }
            }
        }
        colors
    }

    pub fn colors_for_date(&self, date_iso: &str) -> Vec<&str> {
        self.colors_for_date_with_ics(date_iso, &[], today_wib_ymd())
    }
}

/// Builds the unified timeline (merging local Todo items and uncompleted `.ics` occurrences),
/// sorted from smallest `H-x` (most urgent) to furthest, with undated local tasks afterward
/// and completed local tasks at the bottom.
pub fn build_unified_timeline(
    store: &TaskStore,
    ics_events: &[IcsEventInstance],
    selected_date: Option<&str>,
    today_wib: (i32, u32, u32),
) -> Vec<AgendaItem> {
    let mut out: Vec<AgendaItem> = Vec::with_capacity(store.items.len() + ics_events.len());

    for item in &store.items {
        if let Some(sel) = selected_date {
            if item.due_date != sel {
                continue;
            }
        }
        let days = if item.due_date.trim().is_empty() {
            None
        } else {
            days_until_wib(&item.due_date, today_wib)
        };
        let phase = if item.done {
            UrgencyPhase::None
        } else {
            days.map(UrgencyPhase::from_days_until)
                .unwrap_or(UrgencyPhase::None)
        };
        out.push(AgendaItem {
            key: AgendaItemKey::Local(item.id),
            title: item.title.clone(),
            due_date: item.due_date.clone(),
            time_range: item.time_range.clone(),
            days_until: days,
            phase,
            color_hex: item.color_hex.clone(),
            completed: item.done,
            is_ics: false,
            start_minute_wib: 0,
        });
    }

    for ev in ics_events {
        if store.is_ics_completed(&ev.completion_key, &ev.uid) {
            continue;
        }
        if let Some(sel) = selected_date {
            if ev.due_date != sel {
                continue;
            }
        } else if let Some(days) = days_until_wib(&ev.due_date, today_wib) {
            // In the main unfiltered timeline, show recent yesterday overdue (`-1`) through `+60` days
            // so years of historical `.ics` events never clutter the active Todo list.
            if !(-1..=60).contains(&days) {
                continue;
            }
        }
        let days = days_until_wib(&ev.due_date, today_wib);
        let phase = days
            .map(UrgencyPhase::from_days_until)
            .unwrap_or(UrgencyPhase::None);
        out.push(AgendaItem {
            key: AgendaItemKey::Ics(ev.completion_key.clone()),
            title: ev.title.clone(),
            due_date: ev.due_date.clone(),
            time_range: ev.time_range.clone(),
            days_until: days,
            phase,
            color_hex: phase.hex().to_owned(),
            completed: false,
            is_ics: true,
            start_minute_wib: ev.start_minute_wib,
        });
    }

    out.sort_by(|a, b| {
        a.completed
            .cmp(&b.completed)
            .then_with(|| match (a.days_until, b.days_until) {
                (Some(da), Some(db)) => da.cmp(&db),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| a.start_minute_wib.cmp(&b.start_minute_wib))
            .then_with(|| a.title.cmp(&b.title))
    });

    out
}

/// Filters and sorts only the urgent uncompleted items (`days_until <= 7` in WIB: Red `<= 3` and
/// Amber `4..=7`), ordered from smallest `H-x` (most urgent) upward.
pub fn build_urgent_items(
    store: &TaskStore,
    ics_events: &[IcsEventInstance],
    today_wib: (i32, u32, u32),
) -> Vec<AgendaItem> {
    let mut urgent: Vec<AgendaItem> = Vec::new();

    for item in &store.items {
        if item.done || item.due_date.trim().is_empty() {
            continue;
        }
        let Some(days) = days_until_wib(&item.due_date, today_wib) else {
            continue;
        };
        if days <= 7 {
            let phase = UrgencyPhase::from_days_until(days);
            urgent.push(AgendaItem {
                key: AgendaItemKey::Local(item.id),
                title: item.title.clone(),
                due_date: item.due_date.clone(),
                time_range: item.time_range.clone(),
                days_until: Some(days),
                phase,
                color_hex: phase.hex().to_owned(),
                completed: false,
                is_ics: false,
                start_minute_wib: 0,
            });
        }
    }

    for ev in ics_events {
        if store.is_ics_completed(&ev.completion_key, &ev.uid) {
            continue;
        }
        let Some(days) = days_until_wib(&ev.due_date, today_wib) else {
            continue;
        };
        // Include recent overdue (`-1`), today (`H-0`), and upcoming through `H-7`.
        if (-1..=7).contains(&days) {
            let phase = UrgencyPhase::from_days_until(days);
            urgent.push(AgendaItem {
                key: AgendaItemKey::Ics(ev.completion_key.clone()),
                title: ev.title.clone(),
                due_date: ev.due_date.clone(),
                time_range: ev.time_range.clone(),
                days_until: Some(days),
                phase,
                color_hex: phase.hex().to_owned(),
                completed: false,
                is_ics: true,
                start_minute_wib: ev.start_minute_wib,
            });
        }
    }

    urgent.sort_by(|a, b| {
        a.days_until
            .unwrap_or(i64::MAX)
            .cmp(&b.days_until.unwrap_or(i64::MAX))
            .then_with(|| a.start_minute_wib.cmp(&b.start_minute_wib))
            .then_with(|| a.title.cmp(&b.title))
    });

    urgent
}

/// Returns the highest active [`UrgencyPhase`] across `urgent_items` (`Red > Amber > None`).
pub fn highest_urgency_phase(urgent_items: &[AgendaItem]) -> UrgencyPhase {
    urgent_items
        .iter()
        .map(|item| item.phase)
        .max()
        .unwrap_or(UrgencyPhase::None)
}

fn dispatch_async_file_write(path: PathBuf, payload: String) {
    static WRITER_TX: OnceLock<Option<SyncSender<(PathBuf, String)>>> = OnceLock::new();
    let tx_opt = WRITER_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<(PathBuf, String)>(32);
        let spawned = thread::Builder::new()
            .name("lyco-tasks-io".to_owned())
            .spawn(move || {
                while let Ok((mut latest_path, mut latest_payload)) = rx.recv() {
                    while let Ok((next_path, next_payload)) = rx.try_recv() {
                        latest_path = next_path;
                        latest_payload = next_payload;
                    }
                    if let Some(parent) = latest_path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(&latest_path, latest_payload);
                }
            });
        if spawned.is_ok() { Some(tx) } else { None }
    });

    if let Some(tx) = tx_opt {
        let _ = tx.try_send((path, payload));
    }
}

fn tasks_json_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let appdata = std::env::var("APPDATA").ok()?;
    let trimmed = appdata.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed).join("lyco-shell").join("tasks.json"))
}

/// Exact proleptic Gregorian days since `1970-01-01` (Howard Hinnant's civil-to-days formula).
pub fn ymd_to_days(year: i32, month: u32, day: u32) -> i64 {
    let m = month.clamp(1, 12) as i64;
    let d = day.clamp(1, 31) as i64;
    let y = (year as i64) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let doy = ((153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1) as u64;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Converts days since `1970-01-01` back into `(year, month, day)`.
pub fn days_to_ymd(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let final_y = y + if m <= 2 { 1 } else { 0 };
    (final_y as i32, m as u32, d as u32)
}

/// Parses `"YYYY-MM-DD"` strictly and validates calendar bounds.
pub fn parse_ymd(iso: &str) -> Option<(i32, u32, u32)> {
    let trimmed = iso.trim();
    let mut parts = trimmed.split('-');
    let y_str = parts.next()?;
    let m_str = parts.next()?;
    let d_str = parts.next()?;
    if parts.next().is_some() || y_str.len() != 4 || m_str.len() != 2 || d_str.len() != 2 {
        return None;
    }
    let y = y_str.parse::<i32>().ok()?;
    let m = m_str.parse::<u32>().ok()?;
    let d = d_str.parse::<u32>().ok()?;
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

/// Converts a timestamp with `src_offset_minutes` east of UTC into WIB (`UTC+07:00`).
pub fn convert_offset_to_wib(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    src_offset_minutes: i32,
) -> WibDateTime {
    let base_days = ymd_to_days(year, month, day);
    let day_secs = (hour.min(23) as i64) * 3600
        + (minute.min(59) as i64) * 60
        + (second.min(59) as i64);
    let utc_secs = base_days * 86_400 + day_secs - (src_offset_minutes as i64) * 60;
    let wib_secs = utc_secs + (WIB_OFFSET_MINUTES as i64) * 60;

    let wib_days = wib_secs.div_euclid(86_400);
    let rem_secs = wib_secs.rem_euclid(86_400) as u32;
    let (wy, wm, wd) = days_to_ymd(wib_days);
    WibDateTime {
        year: wy,
        month: wm,
        day: wd,
        hour: rem_secs / 3600,
        minute: (rem_secs % 3600) / 60,
        second: rem_secs % 60,
    }
}

/// Returns current exact WIB (`UTC+07:00`) date and time derived from Win32 `GetSystemTime` (UTC).
pub fn current_wib_datetime() -> WibDateTime {
    let utc = unsafe { GetSystemTime() };
    convert_offset_to_wib(
        utc.wYear as i32,
        (utc.wMonth as u32).clamp(1, 12),
        (utc.wDay as u32).clamp(1, 31),
        utc.wHour as u32,
        utc.wMinute as u32,
        utc.wSecond as u32,
        0,
    )
}

/// Returns today's WIB `(year, month, day)` (`UTC+07:00`).
pub fn today_wib_ymd() -> (i32, u32, u32) {
    current_wib_datetime().ymd()
}

/// Computes signed day difference `due_date - today_wib` (`H-x` where `days_until == x`).
pub fn days_until_wib(due_date_iso: &str, today_wib: (i32, u32, u32)) -> Option<i64> {
    let (dy, dm, dd) = parse_ymd(due_date_iso)?;
    let target = ymd_to_days(dy, dm, dd);
    let base = ymd_to_days(today_wib.0, today_wib.1, today_wib.2);
    Some(target - base)
}

/// Returns today's local `(year, month, day)` via Win32 `GetLocalTime`.
pub fn today_ymd() -> (i32, u32, u32) {
    let st = unsafe { GetLocalTime() };
    (
        st.wYear as i32,
        (st.wMonth as u32).clamp(1, 12),
        (st.wDay as u32).clamp(1, 31),
    )
}

pub fn format_ymd(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn month_label(year: i32, month: u32) -> String {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let idx = month.saturating_sub(1).min(11) as usize;
    format!("{} {year}", NAMES[idx])
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Returns weekday of the 1st of `(year, month)` where `0 = Sunday .. 6 = Saturday`.
pub fn first_weekday_sunday0(year: i32, month: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = month.clamp(1, 12) as i32;
    let y = if m < 3 { year - 1 } else { year };
    let dow = (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + 1).rem_euclid(7);
    dow as u32
}

/// Returns weekday (`0 = Sunday .. 6 = Saturday`) for any `(year, month, day)`.
pub fn weekday_sunday0(year: i32, month: u32, day: u32) -> u32 {
    // 1970-01-01 (day 0) was Thursday (4).
    (ymd_to_days(year, month, day) + 4).rem_euclid(7) as u32
}

/// Formats local date & time as `"Wed 23 Dec 2026 19:11"` for the TodoList header.
pub fn format_header_datetime() -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let st = unsafe { GetLocalTime() };
    let dow = DAYS.get(st.wDayOfWeek as usize).copied().unwrap_or("Sun");
    let mon = st
        .wMonth
        .checked_sub(1)
        .and_then(|i| MONTHS.get(i as usize))
        .copied()
        .unwrap_or("Jan");
    format!(
        "{dow} {} {mon} {} {:02}:{:02}",
        st.wDay, st.wYear, st.wHour, st.wMinute
    )
}

/// Builds the 7-column calendar cells for either `Month` or `Week`.
pub fn build_calendar_cells(
    year: i32,
    month: u32,
    anchor_day: u32,
    mode: CalendarViewMode,
) -> Vec<CalendarCell> {
    let m = month.clamp(1, 12);
    let total_days = days_in_month(year, m);
    let first_dow = first_weekday_sunday0(year, m);
    let (prev_y, prev_m) = shift_month(year, m, -1);
    let prev_days = days_in_month(prev_y, prev_m);
    let (next_y, next_m) = shift_month(year, m, 1);

    let mut all_cells: Vec<CalendarCell> = Vec::with_capacity(42);
    for i in 0..first_dow {
        let day = prev_days.saturating_sub(first_dow - 1 - i);
        all_cells.push(CalendarCell {
            year: prev_y,
            month: prev_m,
            day,
            in_current_month: false,
        });
    }
    for day in 1..=total_days {
        all_cells.push(CalendarCell {
            year,
            month: m,
            day,
            in_current_month: true,
        });
    }
    let target_len = if all_cells.len() <= 35 { 35 } else { 42 };
    let mut next_d = 1u32;
    while all_cells.len() < target_len {
        all_cells.push(CalendarCell {
            year: next_y,
            month: next_m,
            day: next_d,
            in_current_month: false,
        });
        next_d += 1;
    }

    match mode {
        CalendarViewMode::Month => all_cells,
        CalendarViewMode::Week => {
            let clamped_day = anchor_day.clamp(1, total_days);
            let anchor_idx = (first_dow + clamped_day - 1) as usize;
            let row_start = (anchor_idx / 7) * 7;
            let row_end = (row_start + 7).min(all_cells.len());
            all_cells[row_start..row_end].to_vec()
        }
    }
}

pub fn shift_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = (year * 12 + (month.clamp(1, 12) as i32 - 1)).saturating_add(delta);
    let new_year = total.div_euclid(12);
    let new_month = (total.rem_euclid(12) + 1) as u32;
    (new_year, new_month)
}

/// Parses `"#RRGGBB"` into normalized `[r, g, b]` floats in `0.0..=1.0`.
pub fn parse_hex_rgb(hex: &str) -> [f32; 3] {
    let bytes = hex.trim().strip_prefix('#').unwrap_or(hex).as_bytes();
    if bytes.len() != 6 {
        return [48.0 / 255.0, 209.0 / 255.0, 88.0 / 255.0];
    }
    let hex_byte = |hi: u8, lo: u8| -> Option<u8> {
        let h = (hi as char).to_digit(16)?;
        let l = (lo as char).to_digit(16)?;
        Some(((h << 4) | l) as u8)
    };
    let (Some(r), Some(g), Some(b)) = (
        hex_byte(bytes[0], bytes[1]),
        hex_byte(bytes[2], bytes[3]),
        hex_byte(bytes[4], bytes[5]),
    ) else {
        return [48.0 / 255.0, 209.0 / 255.0, 88.0 / 255.0];
    };
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

pub fn serialize_tasks_json(items: &[TaskItem]) -> String {
    let mut out = String::from("[\n");
    for (i, item) in items.iter().enumerate() {
        out.push_str("  {\"id\":");
        out.push_str(&item.id.to_string());
        out.push_str(",\"title\":\"");
        out.push_str(&json_escape(&item.title));
        out.push_str("\",\"due_date\":\"");
        out.push_str(&json_escape(&item.due_date));
        out.push_str("\",\"color_hex\":\"");
        out.push_str(&json_escape(&item.color_hex));
        out.push_str("\",\"completed\":");
        out.push_str(if item.done { "true" } else { "false" });
        out.push_str(",\"done\":");
        out.push_str(if item.done { "true" } else { "false" });
        if let Some(ref tr) = item.time_range {
            if !tr.trim().is_empty() {
                out.push_str(",\"time_range\":\"");
                out.push_str(&json_escape(tr));
                out.push('"');
            }
        }
        out.push('}');
        if i + 1 < items.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push(']');
    out
}

pub fn serialize_task_store_json(store: &TaskStore) -> String {
    let mut out = String::from("{\n  \"items\": ");
    out.push_str(&serialize_tasks_json(&store.items));
    out.push_str(",\n  \"completed_ics_uids\": [");
    for (i, uid) in store.completed_ics_uids.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('"');
        out.push_str(&json_escape(uid));
        out.push('"');
    }
    out.push_str("],\n  \"schedule\": {");
    out.push_str("\"date_wib\":\"");
    out.push_str(&json_escape(&store.schedule.date_wib));
    out.push_str("\",\"slot_12_done\":");
    out.push_str(if store.schedule.slot_12_done {
        "true"
    } else {
        "false"
    });
    out.push_str(",\"slot_18_done\":");
    out.push_str(if store.schedule.slot_18_done {
        "true"
    } else {
        "false"
    });
    out.push_str("}\n}\n");
    out
}

/// Parses both the new object-root `tasks.json` (`items` + `completed_ics_uids` + `schedule`)
/// and legacy top-level array `[...]` files seamlessly.
pub fn parse_task_store_json(input: &str) -> TaskStore {
    let trimmed = input.trim_start();
    if trimmed.starts_with('[') {
        let items = parse_tasks_json(trimmed);
        let max_id = items.iter().map(|t| t.id).max().unwrap_or(0);
        return TaskStore {
            items,
            completed_ics_uids: Vec::new(),
            schedule: DailySlotSchedule::default(),
            next_id: max_id.saturating_add(1),
        };
    }

    let items_slice = extract_json_bracket_block(trimmed, "items", b'[', b']').unwrap_or("[]");
    let items = parse_tasks_json(items_slice);
    let max_id = items.iter().map(|t| t.id).max().unwrap_or(0);

    let completed_ics_uids =
        extract_json_bracket_block(trimmed, "completed_ics_uids", b'[', b']')
            .map(parse_json_string_array)
            .unwrap_or_default();

    let schedule = extract_json_bracket_block(trimmed, "schedule", b'{', b'}')
        .map(|sched_obj| DailySlotSchedule {
            date_wib: extract_json_string(sched_obj, "date_wib").unwrap_or_default(),
            slot_12_done: extract_json_bool(sched_obj, "slot_12_done").unwrap_or(false),
            slot_18_done: extract_json_bool(sched_obj, "slot_18_done").unwrap_or(false),
        })
        .unwrap_or_default();

    TaskStore {
        items,
        completed_ics_uids,
        schedule,
        next_id: max_id.saturating_add(1),
    }
}

pub fn parse_tasks_json(input: &str) -> Vec<TaskItem> {
    let mut items = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            let start = i;
            let mut in_str = false;
            let mut escaped = false;
            i += 1;
            while i < bytes.len() {
                let b = bytes[i];
                if in_str {
                    if escaped {
                        escaped = false;
                    } else if b == b'\\' {
                        escaped = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                } else if b == b'"' {
                    in_str = true;
                } else if b == b'}' {
                    let obj = &input[start..=i];
                    if let Some(item) = parse_task_object(obj) {
                        items.push(item);
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    items
}

fn extract_json_bracket_block<'a>(
    input: &'a str,
    key: &str,
    open_ch: u8,
    close_ch: u8,
) -> Option<&'a str> {
    let rest = find_json_field_value_start(input, key)?;
    let bytes = rest.as_bytes();
    if bytes.first().copied() != Some(open_ch) {
        return None;
    }
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == open_ch {
            depth += 1;
        } else if b == close_ch {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return rest.get(..=idx);
            }
        }
    }
    None
}

fn parse_json_string_array(arr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = arr.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            let mut val = String::new();
            let mut escaped = false;
            for c in chars.by_ref() {
                if escaped {
                    match c {
                        '"' => val.push('"'),
                        '\\' => val.push('\\'),
                        'n' => val.push('\n'),
                        'r' => val.push('\r'),
                        't' => val.push('\t'),
                        other => val.push(other),
                    }
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                } else {
                    val.push(c);
                }
            }
            if !val.trim().is_empty() {
                out.push(val);
            }
        }
    }
    out
}

fn parse_task_object(obj: &str) -> Option<TaskItem> {
    let id = extract_json_u64(obj, "id")?;
    let title = extract_json_string(obj, "title")?;
    let due_date = extract_json_string(obj, "due_date").unwrap_or_default();
    let color_hex =
        extract_json_string(obj, "color_hex").unwrap_or_else(|| TASK_COLOR_PALETTE[0].to_owned());
    let done = extract_json_bool(obj, "completed")
        .or_else(|| extract_json_bool(obj, "done"))
        .unwrap_or(false);
    let time_range = extract_json_string(obj, "time_range").filter(|s| !s.trim().is_empty());
    Some(TaskItem {
        id,
        title,
        due_date,
        color_hex,
        done,
        time_range,
    })
}

fn find_json_field_value_start<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let pos = obj.find(&needle)?;
    let rest = &obj[pos + needle.len()..];
    let colon = rest.find(':')?;
    Some(rest[colon + 1..].trim_start())
}

fn extract_json_u64(obj: &str, key: &str) -> Option<u64> {
    let rest = find_json_field_value_start(obj, key)?;
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    rest[..digits_len].parse::<u64>().ok()
}

fn extract_json_bool(obj: &str, key: &str) -> Option<bool> {
    let rest = find_json_field_value_start(obj, key)?;
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_string(obj: &str, key: &str) -> Option<String> {
    let rest = find_json_field_value_start(obj, key)?;
    let mut chars = rest.chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for ch in chars {
        if escaped {
            match ch {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_store_counts_filters_and_json_roundtrip() {
        let items = vec![
            TaskItem {
                id: 1,
                title: "Ship \"v1.2\"".to_owned(),
                due_date: "2026-12-23".to_owned(),
                color_hex: "#30D158".to_owned(),
                done: true,
                time_range: Some("09:00-10:00".to_owned()),
            },
            TaskItem {
                id: 2,
                title: "Review PR".to_owned(),
                due_date: String::new(),
                color_hex: "#0A84FF".to_owned(),
                done: false,
                time_range: None,
            },
        ];

        let mut store = TaskStore {
            items: items.clone(),
            completed_ics_uids: vec![
                "ev1@google.com|2026-12-26".to_owned(),
                "stale@google.com|2026-10-01".to_owned(),
            ],
            schedule: DailySlotSchedule {
                date_wib: "2026-12-25".to_owned(),
                slot_12_done: true,
                slot_18_done: false,
            },
            next_id: 3,
        };

        let full_json = serialize_task_store_json(&store);
        let reparsed = parse_task_store_json(&full_json);
        assert_eq!(reparsed, store);

        // Pruning removes UIDs older than 30 days while keeping recent/future UIDs.
        assert!(store.prune_old_completed_ics((2026, 12, 25)));
        assert_eq!(
            store.completed_ics_uids,
            vec!["ev1@google.com|2026-12-26".to_owned()]
        );

        // Legacy top-level array `tasks.json` still deserializes cleanly.
        let legacy_json = r##"[{"id":7,"title":"Legacy task","due_date":"2026-11-20","color_hex":"#FF9F0A","done":false}]"##;
        let legacy = parse_task_store_json(legacy_json);
        assert_eq!(legacy.items.len(), 1);
        assert_eq!(legacy.items[0].id, 7);
    }

    #[test]
    fn wib_urgency_phases_sorting_and_anti_backlog_schedule() {
        let today = (2026, 12, 25);
        assert_eq!(UrgencyPhase::from_days_until(-1), UrgencyPhase::Red);
        assert_eq!(UrgencyPhase::from_days_until(0), UrgencyPhase::Red);
        assert_eq!(UrgencyPhase::from_days_until(3), UrgencyPhase::Red);
        assert_eq!(UrgencyPhase::from_days_until(4), UrgencyPhase::Amber);
        assert_eq!(UrgencyPhase::from_days_until(7), UrgencyPhase::Amber);
        assert_eq!(UrgencyPhase::from_days_until(8), UrgencyPhase::None);
        assert_eq!(format_hx_badge(1), "H-1");
        assert_eq!(format_hx_badge(0), "H-0");
        assert_eq!(format_hx_badge(-2), "H+2");

        // Wake at 14:00 WIB -> skips 12:00 slot (anti-backlog), triggers wake once, keeps 18:00 active!
        let mut sched = DailySlotSchedule::default();
        let (trig_wake, _) = sched.on_startup_or_wake("2026-12-25", 14, 0, false);
        assert!(trig_wake);
        assert!(sched.slot_12_done);
        assert!(!sched.slot_18_done);

        // Clock tick at 14:05 does NOT re-trigger 12:00; tick at 18:00 DOES trigger 18:00!
        assert!(!sched.on_clock_tick("2026-12-25", 14, 5, false).0);
        assert!(sched.on_clock_tick("2026-12-25", 18, 0, false).0);
        assert!(sched.slot_18_done);

        // Startup at 11:55 WIB (within 10m of 12:00) absorbs 12:00 slot so 12:00 will not spam.
        let mut near_sched = DailySlotSchedule::default();
        assert!(near_sched.on_startup_or_wake("2026-12-25", 11, 55, false).0);
        assert!(near_sched.slot_12_done);
        assert!(!near_sched.slot_18_done);

        // UTC -> WIB midnight rollover (`2026-12-25T18:30:00Z` == `2026-12-26 01:30 WIB`)
        let wib = convert_offset_to_wib(2026, 12, 25, 18, 30, 0, 0);
        assert_eq!((wib.year, wib.month, wib.day, wib.hour, wib.minute), (2026, 12, 26, 1, 30));
        let _ = today;
    }

    #[test]
    fn calendar_math_handles_leap_years_month_shift_and_week_vs_month_grid() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));

        let month_cells = build_calendar_cells(2026, 11, 20, CalendarViewMode::Month);
        assert!(month_cells.len() == 35 || month_cells.len() == 42);
        assert!(month_cells.iter().any(|c| c.in_current_month && c.day == 20));

        let week_cells = build_calendar_cells(2026, 11, 20, CalendarViewMode::Week);
        assert_eq!(week_cells.len(), 7);
        assert!(week_cells.iter().any(|c| c.month == 11 && c.day == 20));
    }
}
