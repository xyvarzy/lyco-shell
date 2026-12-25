use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerReadDCValueIndex, SYSTEM_POWER_STATUS,
};
use windows::core::GUID;

/// Default fallback low-battery threshold percentage when Windows power scheme cannot be queried.
pub const DEFAULT_LOW_BATTERY_THRESHOLD_PCT: u8 = 20;

/// Standard Windows battery power-setting subgroup GUID (`{E73A048D-BF27-4F12-9731-8B2076E8891F}`).
pub const GUID_BATTERY_SUBGROUP: GUID =
    GUID::from_u128(0xE73A048D_BF27_4F12_9731_8B2076E8891F);

/// Standard Windows low-battery level setting GUID (`{8183BA9A-E910-48DA-8769-14AE6DC1170A}`).
pub const GUID_BATTERY_LOW_LEVEL: GUID =
    GUID::from_u128(0x8183BA9A_E910_48DA_8769_14AE6DC1170A);

/// Kind of battery Dynamic Island toast notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryToastKind {
    Charging,
    OnBattery,
    LowBattery,
}

/// Payload for a battery Dynamic Island toast notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryToastEvent {
    pub kind: BatteryToastKind,
    pub percent: u8,
}

/// Charging green (`#30D158`).
pub const COLOR_CHARGING_RGB: [f32; 3] = [0x30 as f32 / 255.0, 0xD1 as f32 / 255.0, 0x58 as f32 / 255.0];
/// Battery Saver amber (`#FF9F0A`).
pub const COLOR_SAVER_AMBER_RGB: [f32; 3] = [0xFF as f32 / 255.0, 0x9F as f32 / 255.0, 0x0A as f32 / 255.0];
/// Full 95..=100% blue (`#0A84FF`).
pub const COLOR_FULL_BLUE_RGB: [f32; 3] = [0x0A as f32 / 255.0, 0x84 as f32 / 255.0, 0xFF as f32 / 255.0];
/// High 70..=94% green (`#30D158`).
pub const COLOR_HIGH_GREEN_RGB: [f32; 3] = [0x30 as f32 / 255.0, 0xD1 as f32 / 255.0, 0x58 as f32 / 255.0];
/// Mid 40..=69% lime (`#A3E635`).
pub const COLOR_MID_LIME_RGB: [f32; 3] = [0xA3 as f32 / 255.0, 0xE6 as f32 / 255.0, 0x35 as f32 / 255.0];
/// Low 20..=39% yellow (`#FFD60A`).
pub const COLOR_LOW_YELLOW_RGB: [f32; 3] = [0xFF as f32 / 255.0, 0xD6 as f32 / 255.0, 0x0A as f32 / 255.0];
/// Critical < 20% red (`#FF453A`).
pub const COLOR_CRITICAL_RED_RGB: [f32; 3] = [0xFF as f32 / 255.0, 0x45 as f32 / 255.0, 0x3A as f32 / 255.0];

const BATTERY_FLAG_CHARGING: u8 = 8;
const BATTERY_FLAG_NO_BATTERY: u8 = 128;
const BATTERY_FLAG_UNKNOWN: u8 = 255;

/// Semantic visual priority tier for battery rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryVisualTone {
    Charging,
    Saver,
    Full,
    High,
    Mid,
    Low,
    Critical,
}

/// Snapshot of system battery state queried via Win32 `GetSystemPowerStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatterySnapshot {
    /// `false` on desktop PCs without a system battery (`BatteryFlag == 128` / unknown).
    pub present: bool,
    /// Raw Win32 `ACLineStatus` (`0` = offline/battery, `1` = online/AC, `255` = unknown).
    pub ac_line_status: u8,
    /// Battery charge percentage clamped to `0..=100`.
    pub percent: u8,
    /// `true` when AC power is online (`ACLineStatus == 1`) or charging flag bit is set.
    pub is_charging: bool,
    /// `true` when Windows Battery Saver is enabled (`SystemStatusFlag == 1`).
    pub is_saver: bool,
}

impl BatterySnapshot {
    /// Maps raw Win32 `SYSTEM_POWER_STATUS` byte fields into a clamped [`BatterySnapshot`].
    pub fn from_raw(
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
    ) -> Self {
        let present = battery_flag != BATTERY_FLAG_UNKNOWN
            && (battery_flag & BATTERY_FLAG_NO_BATTERY) == 0;
        let percent = if battery_life_percent == 255 {
            0
        } else {
            battery_life_percent.min(100)
        };
        let is_charging = ac_line_status == 1 || (battery_flag & BATTERY_FLAG_CHARGING) != 0;
        let is_saver = system_status_flag == 1;

        Self {
            present,
            ac_line_status,
            percent,
            is_charging,
            is_saver,
        }
    }

    /// Resolves visual status priority: `Charging` > `Saver` > 5-level normal charge tier.
    pub fn visual_tone(self) -> BatteryVisualTone {
        if self.is_charging {
            BatteryVisualTone::Charging
        } else if self.is_saver {
            BatteryVisualTone::Saver
        } else {
            match self.percent {
                95..=100 => BatteryVisualTone::Full,
                70..=94 => BatteryVisualTone::High,
                40..=69 => BatteryVisualTone::Mid,
                20..=39 => BatteryVisualTone::Low,
                _ => BatteryVisualTone::Critical,
            }
        }
    }

    /// Returns the RGB fill color inside the battery capsule.
    ///
    /// Charging always uses vibrant green (`#30D158`); otherwise follows the 5-level percentage palette.
    pub fn fill_rgb(self) -> [f32; 3] {
        if self.is_charging {
            return COLOR_CHARGING_RGB;
        }
        match self.percent {
            95..=100 => COLOR_FULL_BLUE_RGB,
            70..=94 => COLOR_HIGH_GREEN_RGB,
            40..=69 => COLOR_MID_LIME_RGB,
            20..=39 => COLOR_LOW_YELLOW_RGB,
            _ => COLOR_CRITICAL_RED_RGB,
        }
    }

    /// Returns `true` when the battery percentage label should be highlighted in critical red.
    pub fn is_critical_text(self) -> bool {
        self.present && !self.is_charging && self.percent < 20
    }
}

/// Queries the current battery status from Windows via `GetSystemPowerStatus`.
///
/// Returns `BatterySnapshot::default()` (`present = false`) on error.
pub fn read_battery_snapshot() -> BatterySnapshot {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a valid mutable stack struct passed to Win32 `GetSystemPowerStatus`.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return BatterySnapshot::default();
    }
    BatterySnapshot::from_raw(
        status.ACLineStatus,
        status.BatteryFlag,
        status.BatteryLifePercent,
        status.SystemStatusFlag,
    )
}

/// Reads the active Windows power plan's DC **Low battery level** percentage via
/// `PowerGetActiveScheme` and `PowerReadDCValueIndex` (`GUID_BATTERY_SUBGROUP` /
/// `GUID_BATTERY_LOW_LEVEL`), falling back safely to `20%` if the API fails.
pub fn read_low_battery_threshold_pct() -> u8 {
    let mut scheme_ptr: *mut GUID = std::ptr::null_mut();
    let get_err = unsafe { PowerGetActiveScheme(None, &mut scheme_ptr) };
    if get_err.0 != 0 || scheme_ptr.is_null() {
        return DEFAULT_LOW_BATTERY_THRESHOLD_PCT;
    }

    let mut value: u32 = 0;
    let read_err = unsafe {
        PowerReadDCValueIndex(
            None,
            Some(scheme_ptr),
            Some(&GUID_BATTERY_SUBGROUP),
            Some(&GUID_BATTERY_LOW_LEVEL),
            &mut value,
        )
    };
    let _ = unsafe { LocalFree(Some(HLOCAL(scheme_ptr as *mut std::ffi::c_void))) };

    if read_err != 0 || value == 0 {
        return DEFAULT_LOW_BATTERY_THRESHOLD_PCT;
    }
    value.clamp(1, 100) as u8
}

#[cfg(test)]
mod tests {
    use super::{
        BatterySnapshot, BatteryVisualTone, COLOR_CHARGING_RGB, COLOR_CRITICAL_RED_RGB,
        COLOR_FULL_BLUE_RGB, COLOR_HIGH_GREEN_RGB, COLOR_LOW_YELLOW_RGB, COLOR_MID_LIME_RGB,
    };

    #[test]
    fn desktop_without_battery_sets_present_false() {
        let snap = BatterySnapshot::from_raw(1, 128, 255, 0);
        assert!(!snap.present);
        assert_eq!(snap.percent, 0);
        assert!(!snap.is_critical_text());
    }

    #[test]
    fn percent_is_clamped_safely() {
        let unknown = BatterySnapshot::from_raw(0, 1, 255, 0);
        assert!(unknown.present);
        assert_eq!(unknown.percent, 0);

        let over = BatterySnapshot::from_raw(0, 1, 140, 0);
        assert_eq!(over.percent, 100);
    }

    #[test]
    fn status_priority_and_five_level_colors_match_spec() {
        // Charging takes top priority over Saver and Critical level.
        let charging_low = BatterySnapshot::from_raw(1, 8, 12, 1);
        assert_eq!(charging_low.visual_tone(), BatteryVisualTone::Charging);
        assert_eq!(charging_low.fill_rgb(), COLOR_CHARGING_RGB);
        assert!(!charging_low.is_critical_text());

        // Battery Saver takes priority over normal level tone when not charging.
        let saver = BatterySnapshot::from_raw(0, 1, 55, 1);
        assert_eq!(saver.visual_tone(), BatteryVisualTone::Saver);
        assert_eq!(saver.fill_rgb(), COLOR_MID_LIME_RGB);
        assert!(!saver.is_critical_text());

        // 5-level normal battery colors.
        let full = BatterySnapshot::from_raw(0, 1, 95, 0);
        assert_eq!(full.visual_tone(), BatteryVisualTone::Full);
        assert_eq!(full.fill_rgb(), COLOR_FULL_BLUE_RGB);

        let high = BatterySnapshot::from_raw(0, 1, 70, 0);
        assert_eq!(high.visual_tone(), BatteryVisualTone::High);
        assert_eq!(high.fill_rgb(), COLOR_HIGH_GREEN_RGB);

        let mid = BatterySnapshot::from_raw(0, 1, 40, 0);
        assert_eq!(mid.visual_tone(), BatteryVisualTone::Mid);
        assert_eq!(mid.fill_rgb(), COLOR_MID_LIME_RGB);

        let low = BatterySnapshot::from_raw(0, 1, 20, 0);
        assert_eq!(low.visual_tone(), BatteryVisualTone::Low);
        assert_eq!(low.fill_rgb(), COLOR_LOW_YELLOW_RGB);
        assert!(!low.is_critical_text());

        let critical = BatterySnapshot::from_raw(0, 4, 19, 0);
        assert_eq!(critical.visual_tone(), BatteryVisualTone::Critical);
        assert_eq!(critical.fill_rgb(), COLOR_CRITICAL_RED_RGB);
        assert!(critical.is_critical_text());
    }
}
