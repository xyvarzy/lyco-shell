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
  pinnedAppsCount: 1,
  hiddenTaskbarPinsCount: 0,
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
      hiddenTaskbarPinsCount: input.clearHiddenTaskbarPins
        ? 0
        : FALLBACK_CONFIG.hiddenTaskbarPinsCount,
    };
  }
  return invoke<ConfigPayload>("save_config", { input });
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
