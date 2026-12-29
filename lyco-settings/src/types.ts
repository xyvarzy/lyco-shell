export type DockTheme = "dark" | "light" | "acrylic" | "translucent";

export type DockSize = "small" | "medium" | "large";

export type DockVisibilityMode = "always_show" | "smart_hide" | "auto_hide";

export type DockMagnification = 0 | 25 | 50 | 75 | 100;

export type SettingsTheme = "pitch" | "dark" | "light";

export type AppLanguage = "en" | "id";

export type SegmentId = "general" | "shell" | "notch";

export interface SectionDef {
  id: string;
  label: string;
}

export interface SegmentDef {
  id: SegmentId;
  label: string;
  description: string;
  sections: readonly SectionDef[];
}

export type BatteryDisplayMode = "icon" | "percent" | "icon_and_percent" | "none";

export type NotchSurfaceStyle = "pitch" | "dark" | "light";
export type CompactDateFormat = "day_month_short" | "day_month_numeric" | "none";
export type ShortcutAutoCloseMode = "auto_close_5s" | "esc_only";
export type WhatsAppNotifPrivacy = "count_only" | "sender_only" | "full";
export type NotchLanguage = "en" | "id";
export type NotchMonitorMode = "primary_follow_hover" | "all_monitors";
export type LycoduckMode = "auto" | "wake_up" | "productive" | "sleep";

export type LycoPalette =
  | "default"
  | "disable"
  | "merah"
  | "kuning"
  | "hijau"
  | "biru"
  | "ungu"
  | "pink"
  | "orange";

export interface NotchConfigPayload {
  enabled: boolean;
  autoHideFullscreen: boolean;
  autoHideMaximized?: boolean;
  allowHoverOnFullscreen?: boolean;
  showBarOnFullscreen?: boolean;
  expandOnHover?: boolean;
  floatingPill?: boolean;
  surfaceStyle?: NotchSurfaceStyle;
  borderRim?: boolean;
  autoCollapseDelayMs?: number;
  batteryDisplay?: BatteryDisplayMode;
  compactDateFormat?: CompactDateFormat;
  shortcutAutoCloseMode?: ShortcutAutoCloseMode;
  whatsappNotifPrivacy?: WhatsAppNotifPrivacy;
  batteryAlertsEnabled?: boolean;
  lycoPalet?: LycoPalette;
  lycoduckMode?: LycoduckMode;
  homeAnimationEnabled?: boolean;
  homeNickname?: string;
  notchLanguage?: NotchLanguage;
  geminiApiKey?: string;
  calendarIcsUrl?: string;
  monitorIndex: number;
  monitorMode?: NotchMonitorMode;
}

export interface ConfigPayload {
  configPath: string;
  fileExists: boolean;
  shellEnabled: boolean;
  settingsTheme?: SettingsTheme;
  language?: AppLanguage;
  dockEnabled: boolean;
  dockTheme: DockTheme;
  dockMagnification: DockMagnification;
  dockSize: DockSize;
  dockVisibility?: DockVisibilityMode;
  switcherScrimEnabled: boolean;
  stageManagerEnabled?: boolean;
  pinnedAppsCount: number;
  hiddenTaskbarPinsCount: number;
  notch: NotchConfigPayload;
}

export interface NotchSaveInput {
  enabled?: boolean;
  autoHideFullscreen?: boolean;
  autoHideMaximized?: boolean;
  allowHoverOnFullscreen?: boolean;
  showBarOnFullscreen?: boolean;
  expandOnHover?: boolean;
  floatingPill?: boolean;
  surfaceStyle?: NotchSurfaceStyle;
  borderRim?: boolean;
  autoCollapseDelayMs?: number;
  batteryDisplay?: BatteryDisplayMode;
  compactDateFormat?: CompactDateFormat;
  shortcutAutoCloseMode?: ShortcutAutoCloseMode;
  whatsappNotifPrivacy?: WhatsAppNotifPrivacy;
  batteryAlertsEnabled?: boolean;
  lycoPalet?: LycoPalette;
  lycoduckMode?: LycoduckMode;
  homeAnimationEnabled?: boolean;
  homeNickname?: string;
  notchLanguage?: NotchLanguage;
  geminiApiKey?: string;
  calendarIcsUrl?: string;
  monitorMode?: NotchMonitorMode;
}

export interface SaveConfigInput {
  shellEnabled?: boolean;
  settingsTheme?: SettingsTheme;
  language?: AppLanguage;
  dockEnabled?: boolean;
  dockTheme?: DockTheme;
  dockMagnification?: DockMagnification;
  dockSize?: DockSize;
  dockVisibility?: DockVisibilityMode;
  switcherScrimEnabled?: boolean;
  stageManagerEnabled?: boolean;
  clearHiddenTaskbarPins?: boolean;
  notch?: NotchSaveInput;
}

export interface ModuleStatusPayload {
  shellInstalled: boolean;
  shellRunning: boolean;
  shellPath: string | null;
  notchInstalled: boolean;
  notchRunning: boolean;
  notchPath: string | null;
}
