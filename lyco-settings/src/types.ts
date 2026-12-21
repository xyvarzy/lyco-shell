export type DockTheme = "dark" | "light" | "acrylic" | "translucent";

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

export interface ConfigPayload {
  configPath: string;
  fileExists: boolean;
  shellEnabled: boolean;
  dockEnabled: boolean;
  dockTheme: DockTheme;
  pinnedAppsCount: number;
  hiddenTaskbarPinsCount: number;
}

export interface SaveConfigInput {
  shellEnabled?: boolean;
  dockEnabled?: boolean;
  dockTheme?: DockTheme;
  clearHiddenTaskbarPins?: boolean;
}

export interface ModuleStatusPayload {
  shellInstalled: boolean;
  shellRunning: boolean;
  shellPath: string | null;
  notchInstalled: boolean;
  notchRunning: boolean;
  notchPath: string | null;
}
