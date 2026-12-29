import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type {
  ConfigPayload,
  ModuleStatusPayload,
  SaveConfigInput,
} from "../types";

const FALLBACK_CONFIG: ConfigPayload = {
  configPath: "config.toml",
  fileExists: false,
  shellEnabled: true,
  dockEnabled: true,
  dockTheme: "dark",
  dockMagnification: 50,
  dockSize: "small",
  dockVisibility: "always_show",
  switcherScrimEnabled: true,
  pinnedAppsCount: 1,
  hiddenTaskbarPinsCount: 0,
  notch: {
    enabled: true,
    autoHideFullscreen: true,
    autoHideMaximized: true,
    allowHoverOnFullscreen: false,
    showBarOnFullscreen: false,
    expandOnHover: true,
    floatingPill: false,
    surfaceStyle: "light",
    borderRim: true,
    autoCollapseDelayMs: 2000,
    batteryDisplay: "icon_and_percent",
    compactDateFormat: "day_month_short",
    shortcutAutoCloseMode: "auto_close_5s",
    whatsappNotifPrivacy: "sender_only",
    batteryAlertsEnabled: true,
    lycoPalet: "default",
    geminiApiKey: "",
    calendarIcsUrl: "",
    monitorIndex: 0,
    monitorMode: "primary_follow_hover",
  },
};

const FALLBACK_MODULE_STATUS: ModuleStatusPayload = {
  shellInstalled: false,
  shellRunning: false,
  shellPath: null,
  notchInstalled: false,
  notchRunning: false,
  notchPath: null,
};

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function fetchConfig(): Promise<ConfigPayload> {
  if (!isTauriRuntime()) {
    return FALLBACK_CONFIG;
  }
  return invoke<ConfigPayload>("get_config");
}

export async function persistConfig(
  input: SaveConfigInput,
): Promise<ConfigPayload> {
  if (!isTauriRuntime()) {
    return {
      ...FALLBACK_CONFIG,
      fileExists: true,
      shellEnabled: input.shellEnabled ?? FALLBACK_CONFIG.shellEnabled,
      dockEnabled: input.dockEnabled ?? FALLBACK_CONFIG.dockEnabled,
      dockTheme: input.dockTheme ?? FALLBACK_CONFIG.dockTheme,
      dockMagnification:
        input.dockMagnification ?? FALLBACK_CONFIG.dockMagnification,
      dockSize: input.dockSize ?? FALLBACK_CONFIG.dockSize,
      dockVisibility: input.dockVisibility ?? FALLBACK_CONFIG.dockVisibility,
      switcherScrimEnabled:
        input.switcherScrimEnabled ?? FALLBACK_CONFIG.switcherScrimEnabled,
      hiddenTaskbarPinsCount: input.clearHiddenTaskbarPins
        ? 0
        : FALLBACK_CONFIG.hiddenTaskbarPinsCount,
      notch: {
        ...FALLBACK_CONFIG.notch,
        enabled: input.notch?.enabled ?? FALLBACK_CONFIG.notch.enabled,
        autoHideFullscreen:
          input.notch?.autoHideFullscreen ??
          FALLBACK_CONFIG.notch.autoHideFullscreen,
        autoHideMaximized:
          input.notch?.autoHideMaximized ??
          FALLBACK_CONFIG.notch.autoHideMaximized,
        allowHoverOnFullscreen:
          input.notch?.allowHoverOnFullscreen ??
          FALLBACK_CONFIG.notch.allowHoverOnFullscreen,
        showBarOnFullscreen:
          (input.notch?.allowHoverOnFullscreen ??
            FALLBACK_CONFIG.notch.allowHoverOnFullscreen)
            ? (input.notch?.showBarOnFullscreen ??
                FALLBACK_CONFIG.notch.showBarOnFullscreen)
            : false,
        expandOnHover:
          input.notch?.expandOnHover ?? FALLBACK_CONFIG.notch.expandOnHover,
        floatingPill:
          input.notch?.floatingPill ?? FALLBACK_CONFIG.notch.floatingPill,
        surfaceStyle:
          input.notch?.surfaceStyle ?? FALLBACK_CONFIG.notch.surfaceStyle,
        borderRim: input.notch?.borderRim ?? FALLBACK_CONFIG.notch.borderRim,
        autoCollapseDelayMs:
          input.notch?.autoCollapseDelayMs ??
          FALLBACK_CONFIG.notch.autoCollapseDelayMs,
        batteryDisplay:
          input.notch?.batteryDisplay ?? FALLBACK_CONFIG.notch.batteryDisplay,
        compactDateFormat:
          input.notch?.compactDateFormat ??
          FALLBACK_CONFIG.notch.compactDateFormat,
        shortcutAutoCloseMode:
          input.notch?.shortcutAutoCloseMode ??
          FALLBACK_CONFIG.notch.shortcutAutoCloseMode,
        whatsappNotifPrivacy:
          input.notch?.whatsappNotifPrivacy ??
          FALLBACK_CONFIG.notch.whatsappNotifPrivacy,
        batteryAlertsEnabled:
          input.notch?.batteryAlertsEnabled ??
          FALLBACK_CONFIG.notch.batteryAlertsEnabled,
        lycoPalet: input.notch?.lycoPalet ?? FALLBACK_CONFIG.notch.lycoPalet,
        geminiApiKey:
          input.notch?.geminiApiKey ?? FALLBACK_CONFIG.notch.geminiApiKey,
        calendarIcsUrl:
          input.notch?.calendarIcsUrl ?? FALLBACK_CONFIG.notch.calendarIcsUrl,
        monitorMode:
          input.notch?.monitorMode ?? FALLBACK_CONFIG.notch.monitorMode,
      },
    };
  }
  return invoke<ConfigPayload>("save_config", { input });
}

export async function triggerReloadShell(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>("reload_shell");
}

export async function triggerReloadNotch(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>("reload_notch");
}

export async function fetchModuleStatus(): Promise<ModuleStatusPayload> {
  if (!isTauriRuntime()) {
    return FALLBACK_MODULE_STATUS;
  }
  return invoke<ModuleStatusPayload>("get_module_status");
}

export async function launchModule(
  moduleName: "shell" | "notch",
): Promise<ModuleStatusPayload> {
  if (!isTauriRuntime()) {
    return FALLBACK_MODULE_STATUS;
  }
  return invoke<ModuleStatusPayload>("launch_module", { module: moduleName });
}

export async function fetchAutostartEnabled(): Promise<boolean> {
  if (!isTauriRuntime()) {
    return false;
  }
  return invoke<boolean>("get_autostart_enabled");
}

export async function persistAutostartEnabled(
  enabled: boolean,
): Promise<boolean> {
  if (!isTauriRuntime()) {
    return enabled;
  }
  return invoke<boolean>("set_autostart_enabled", { enabled });
}

export async function openConfigFolder(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>("open_config_folder");
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!isTauriRuntime()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await invoke<void>("open_external_url", { url });
}

export async function resetConfigToDefaults(): Promise<ConfigPayload> {
  if (!isTauriRuntime()) {
    return FALLBACK_CONFIG;
  }
  return invoke<ConfigPayload>("reset_config_to_defaults");
}

export async function minimizeAppWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().minimize();
}

export async function closeAppWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().close();
}

export async function startWindowDrag(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().startDragging();
}
