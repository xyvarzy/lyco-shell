use std::fs;
use std::path::PathBuf;

use windows::Win32::System::SystemInformation::GetLocalTime;

/// Curated high-contrast accent colors for task dots and badges.
pub const TASK_COLOR_PALETTE: [&str; 5] = [
    "#30D158", // Green
    "#0A84FF", // Blue
    "#FF9F0A", // Amber
    "#BF5AF2", // Purple
    "#FF453A", // Red
];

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

/// Single persistent To-Do item rendered in Slide 2 (`NotchSlide::Tasks`) and the Calendar view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskItem {
    pub id: u64,
    pub title: String,
    /// ISO date string `"YYYY-MM-DD"`.
    pub due_date: String,
    /// Hex RGB color string (e.g. `"#30D158"`).
    pub color_hex: String,
    pub done: bool,
    /// Optional execution time range (e.g. `"09:00-10:00"`), backward-compatible with old JSON.
    pub time_range: Option<String>,
}

/// Persistent To-Do list store backed by `%APPDATA%\lyco-shell\tasks.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskStore {
    pub items: Vec<TaskItem>,
    next_id: u64,
}

impl TaskStore {
    pub fn load() -> Self {
        let Some(path) = tasks_json_path() else {
            return Self {
                items: Vec::new(),
                next_id: 1,
            };
        };
        let Ok(contents) = fs::read_to_string(&path) else {
            return Self {
                items: Vec::new(),
                next_id: 1,
            };
        };
        let items = parse_tasks_json(&contents);
        let max_id = items.iter().map(|t| t.id).max().unwrap_or(0);
        Self {
            items,
            next_id: max_id.saturating_add(1),
        }
    }

    pub fn save(&self) {
        let Some(path) = tasks_json_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let payload = serialize_tasks_json(&self.items);
        let _ = fs::write(&path, payload);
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
        self.items.push(TaskItem {
            id,
            title: clean_title.to_owned(),
            due_date,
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

    /// Returns up to 3 distinct hex color strings for tasks scheduled on `date_iso`.
    pub fn colors_for_date(&self, date_iso: &str) -> Vec<&str> {
        let mut colors: Vec<&str> = Vec::new();
        for item in &self.items {
            if item.due_date == date_iso {
                let c = item.color_hex.as_str();
                if !colors.contains(&c) {
                    colors.push(c);
                    if colors.len() >= 3 {
                        break;
                    }
                }
            }
        }
        colors
    }
}

fn tasks_json_path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    let trimmed = appdata.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed).join("lyco-shell").join("tasks.json"))
}

/// Returns today's local `(year, month, day)` via Win32 `GetLocalTime`.
pub fn today_ymd() -> (i32, u32, u32) {
    let st = unsafe { GetLocalTime() };
    (
        st.wYear as i32,
        (st.wMonth as u32).max(1).min(12),
        (st.wDay as u32).max(1).min(31),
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
    let m = month.max(1).min(12) as i32;
    let y = if m < 3 { year - 1 } else { year };
    let dow = (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + 1).rem_euclid(7);
    dow as u32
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

/// Builds the 7-column calendar cells for either `Month` (35/42 cells with leading/trailing
/// adjacent-month days) or `Week` (7 cells for the week containing `(year, month, anchor_day)`).
pub fn build_calendar_cells(
    year: i32,
    month: u32,
    anchor_day: u32,
    mode: CalendarViewMode,
) -> Vec<CalendarCell> {
    let m = month.max(1).min(12);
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
            let clamped_day = anchor_day.max(1).min(total_days);
            let anchor_idx = (first_dow + clamped_day - 1) as usize;
            let row_start = (anchor_idx / 7) * 7;
            let row_end = (row_start + 7).min(all_cells.len());
            all_cells[row_start..row_end].to_vec()
        }
    }
}

pub fn shift_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = (year * 12 + (month.max(1).min(12) as i32 - 1)).saturating_add(delta);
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
        out.push_str("\",\"done\":");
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

fn parse_task_object(obj: &str) -> Option<TaskItem> {
    let id = extract_json_u64(obj, "id")?;
    let title = extract_json_string(obj, "title")?;
    let due_date = extract_json_string(obj, "due_date").unwrap_or_default();
    let color_hex =
        extract_json_string(obj, "color_hex").unwrap_or_else(|| TASK_COLOR_PALETTE[0].to_owned());
    let done = extract_json_bool(obj, "done").unwrap_or(false);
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
                due_date: "2026-12-23".to_owned(),
                color_hex: "#0A84FF".to_owned(),
                done: false,
                time_range: None,
            },
        ];

        let json = serialize_tasks_json(&items);
        let parsed = parse_tasks_json(&json);
        assert_eq!(parsed, items);

        // Old tasks.json without `time_range` still deserializes cleanly (`time_range == None`).
        let legacy_json = r##"[{"id":7,"title":"Legacy task","due_date":"2026-11-20","color_hex":"#FF9F0A","done":false}]"##;
        let legacy = parse_tasks_json(legacy_json);
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].id, 7);
        assert_eq!(legacy[0].time_range, None);

        let store = TaskStore { items, next_id: 3 };
        assert_eq!(store.done_count(), 1);
        assert_eq!(store.total_count(), 2);
        assert_eq!(store.tasks_for_date("2026-12-23").len(), 2);
        assert_eq!(store.colors_for_date("2026-12-23"), vec!["#30D158", "#0A84FF"]);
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
