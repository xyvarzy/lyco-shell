export type DockTheme = "dark" | "light" | "frosted" | "acrylic" | "translucent";

export type DockSize = "small" | "medium" | "large";

export type DockMagnification = 0 | 25 | 50 | 75 | 100;

export type SettingsTheme = "dark" | "light";

export type SegmentId = "general" | "shell" | "notch";

export interface SectionDef {
  id: string;
  label: string;
}

export interface SegmentDef {
  id: SegmentId;
  label: string;
  badge?: string;
  description: string;
  sections: readonly SectionDef[];
}

export type BatteryDisplayMode = "icon" | "percent" | "icon_and_percent";

export type CompactDateFormat = "day_month_short" | "day_month_numeric";

export interface NotchConfigPayload {
  enabled: boolean;
  autoHideFullscreen: boolean;
  autoHideMaximized?: boolean;
  allowHoverOnFullscreen?: boolean;
  showBarOnFullscreen?: boolean;
  expandOnHover?: boolean;
  floatingPill?: boolean;
  autoCollapseDelayMs?: number;
  batteryDisplay?: BatteryDisplayMode;
  compactDateFormat?: CompactDateFormat;
  monitorIndex: number;
}

export interface ConfigPayload {
  configPath: string;
  fileExists: boolean;
  shellEnabled: boolean;
  dockEnabled: boolean;
  dockTheme: DockTheme;
  dockMagnification: DockMagnification;
  dockSize: DockSize;
  switcherScrimEnabled: boolean;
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
  autoCollapseDelayMs?: number;
  batteryDisplay?: BatteryDisplayMode;
  compactDateFormat?: CompactDateFormat;
}

export interface SaveConfigInput {
  shellEnabled?: boolean;
  dockEnabled?: boolean;
  dockTheme?: DockTheme;
  dockMagnification?: DockMagnification;
  dockSize?: DockSize;
  switcherScrimEnabled?: boolean;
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
