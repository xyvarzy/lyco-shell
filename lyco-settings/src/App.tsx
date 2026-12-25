import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  Layers,
  Minus,
  PanelTop,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  X,
} from "lucide-react";
import { SEGMENTS, getSegmentById } from "./config/navigation";
import { useScrollSpy } from "./hooks/useScrollSpy";
import {
  closeAppWindow,
  fetchAutostartEnabled,
  fetchConfig,
  fetchModuleStatus,
  launchModule,
  minimizeAppWindow,
  openConfigFolder,
  openExternalUrl,
  persistAutostartEnabled,
  persistConfig,
  resetConfigToDefaults,
  startWindowDrag,
} from "./lib/tauri";
import { GeneralPage } from "./pages/GeneralPage";
import { NotchPage } from "./pages/NotchPage";
import { ShellPage } from "./pages/ShellPage";
import type {
  ConfigPayload,
  ModuleStatusPayload,
  NotchSurfaceStyle,
  SaveConfigInput,
  SegmentId,
  SettingsTheme,
} from "./types";

const MODULE_POLL_INTERVAL_MS = 3000;

const SEGMENT_ICONS: Record<SegmentId, React.ReactNode> = {
  general: <SlidersHorizontal size={15} strokeWidth={1.8} />,
  shell: <Layers size={15} strokeWidth={1.8} />,
  notch: <PanelTop size={15} strokeWidth={1.8} />,
};

function resolveThemeClass(style: NotchSurfaceStyle | undefined): SettingsTheme {
  if (style === "pitch" || style === "dark" || style === "light") {
    return style;
  }
  return "light";
}

function mergeConfigWithPatch(
  prev: ConfigPayload,
  patch: SaveConfigInput,
): ConfigPayload {
  return {
    ...prev,
    shellEnabled: patch.shellEnabled ?? prev.shellEnabled,
    settingsTheme: patch.settingsTheme ?? prev.settingsTheme,
    dockEnabled: patch.dockEnabled ?? prev.dockEnabled,
    dockTheme: patch.dockTheme ?? prev.dockTheme,
    dockMagnification: patch.dockMagnification ?? prev.dockMagnification,
    dockSize: patch.dockSize ?? prev.dockSize,
    switcherScrimEnabled:
      patch.switcherScrimEnabled ?? prev.switcherScrimEnabled,
    hiddenTaskbarPinsCount: patch.clearHiddenTaskbarPins
      ? 0
      : prev.hiddenTaskbarPinsCount,
    notch: patch.notch
      ? {
          ...prev.notch,
          enabled: patch.notch.enabled ?? prev.notch.enabled,
          autoHideFullscreen:
            patch.notch.autoHideFullscreen ?? prev.notch.autoHideFullscreen,
          autoHideMaximized:
            patch.notch.autoHideMaximized ?? prev.notch.autoHideMaximized,
          allowHoverOnFullscreen:
            patch.notch.allowHoverOnFullscreen ??
            prev.notch.allowHoverOnFullscreen,
          showBarOnFullscreen:
            (patch.notch.allowHoverOnFullscreen ??
              prev.notch.allowHoverOnFullscreen)
              ? (patch.notch.showBarOnFullscreen ??
                  prev.notch.showBarOnFullscreen)
              : false,
          expandOnHover: patch.notch.expandOnHover ?? prev.notch.expandOnHover,
          floatingPill: patch.notch.floatingPill ?? prev.notch.floatingPill,
          surfaceStyle: patch.notch.surfaceStyle ?? prev.notch.surfaceStyle,
          borderRim: patch.notch.borderRim ?? prev.notch.borderRim,
          autoCollapseDelayMs:
            patch.notch.autoCollapseDelayMs ?? prev.notch.autoCollapseDelayMs,
          batteryDisplay:
            patch.notch.batteryDisplay ?? prev.notch.batteryDisplay,
          compactDateFormat:
            patch.notch.compactDateFormat ?? prev.notch.compactDateFormat,
          shortcutAutoCloseMode:
            patch.notch.shortcutAutoCloseMode ??
            prev.notch.shortcutAutoCloseMode,
          whatsappNotifPrivacy:
            patch.notch.whatsappNotifPrivacy ?? prev.notch.whatsappNotifPrivacy,
          batteryAlertsEnabled:
            patch.notch.batteryAlertsEnabled ?? prev.notch.batteryAlertsEnabled,
          lycoPalet: patch.notch.lycoPalet ?? prev.notch.lycoPalet,
          geminiApiKey: patch.notch.geminiApiKey ?? prev.notch.geminiApiKey,
          calendarIcsUrl:
            patch.notch.calendarIcsUrl ?? prev.notch.calendarIcsUrl,
        }
      : prev.notch,
  };
}

function mergeSavePatches(
  prev: SaveConfigInput,
  next: SaveConfigInput,
): SaveConfigInput {
  return {
    ...prev,
    ...next,
    notch:
      prev.notch || next.notch
        ? { ...(prev.notch ?? {}), ...(next.notch ?? {}) }
        : undefined,
  };
}

export default function App() {
  const [activeSegment, setActiveSegment] = useState<SegmentId>("general");
  const [config, setConfig] = useState<ConfigPayload>({
    configPath: "config.toml",
    fileExists: false,
    shellEnabled: true,
    settingsTheme: "light",
    dockEnabled: true,
    dockTheme: "dark",
    dockMagnification: 50,
    dockSize: "small",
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
    },
  });
  const [moduleStatus, setModuleStatus] = useState<ModuleStatusPayload>({
    shellInstalled: false,
    shellRunning: false,
    shellPath: null,
    notchInstalled: false,
    notchRunning: false,
    notchPath: null,
  });
  const [autostartEnabled, setAutostartEnabled] = useState(false);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [shellTransition, setShellTransition] = useState<
    "starting" | "stopping" | null
  >(null);
  const [syncState, setSyncState] = useState<
    "loading" | "synced" | "saving" | "error"
  >("loading");
  const [savedConfig, setSavedConfig] = useState<ConfigPayload | null>(null);
  const [pendingPatch, setPendingPatch] = useState<SaveConfigInput>({});
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const mainScrollRef = useRef<HTMLElement | null>(null);

  const currentSegmentDef = useMemo(
    () => getSegmentById(activeSegment),
    [activeSegment],
  );
  const currentSectionIds = useMemo(
    () => currentSegmentDef.sections.map((section) => section.id),
    [currentSegmentDef],
  );

  const { activeSectionId, scrollToSection } = useScrollSpy(
    mainScrollRef,
    currentSectionIds,
    activeSegment,
  );

  const activeTheme = resolveThemeClass(config.settingsTheme);

  // Sync Pitch Black / Dark / Light class on root `<html>` element directly with config.
  useEffect(() => {
    const root = document.documentElement;
    root.classList.remove("pitch", "dark", "light");
    root.classList.add(activeTheme);
  }, [activeTheme]);

  const hasUnsavedChanges = useMemo(() => {
    if (!savedConfig) return false;
    return JSON.stringify(config) !== JSON.stringify(savedConfig);
  }, [config, savedConfig]);

  const loadConfig = useCallback(async () => {
    try {
      const latest = await fetchConfig();
      setConfig(latest);
      setSavedConfig(latest);
      setPendingPatch({});
      setErrorMessage(null);
      setSyncState("synced");
    } catch (err) {
      setSyncState("error");
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  }, []);

  const refreshModules = useCallback(async () => {
    try {
      const status = await fetchModuleStatus();
      setModuleStatus(status);
    } catch {
      // Keep previous status if transient query error occurs.
    }
  }, []);

  const refreshAutostart = useCallback(async () => {
    try {
      const enabled = await fetchAutostartEnabled();
      setAutostartEnabled(enabled);
    } catch {
      // Non-fatal if registry query fails.
    }
  }, []);

  const refreshAll = useCallback(async () => {
    await Promise.all([loadConfig(), refreshModules(), refreshAutostart()]);
  }, [loadConfig, refreshModules, refreshAutostart]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  // Keep Settings in sync when the window regains focus (without discarding unsaved edits).
  useEffect(() => {
    const onFocus = () => {
      if (hasUnsavedChanges) {
        void Promise.all([refreshModules(), refreshAutostart()]);
      } else {
        void refreshAll();
      }
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [hasUnsavedChanges, refreshAll, refreshAutostart, refreshModules]);

  // Lightweight 3-second poll for module installed/running state.
  useEffect(() => {
    const id = window.setInterval(() => {
      if (!document.hidden) {
        void refreshModules();
      }
    }, MODULE_POLL_INTERVAL_MS);
    return () => window.clearInterval(id);
  }, [refreshModules]);

  const stageUpdate = useCallback((patch: SaveConfigInput) => {
    setConfig((prev) => mergeConfigWithPatch(prev, patch));
    setPendingPatch((prev) => mergeSavePatches(prev, patch));
    setErrorMessage(null);
  }, []);

  const applyUpdate = useCallback(
    async (patch: SaveConfigInput) => {
      setConfig((prev) => mergeConfigWithPatch(prev, patch));
      setSyncState("saving");
      setErrorMessage(null);

      try {
        const saved = await persistConfig(patch);
        setConfig(saved);
        setSavedConfig(saved);
        setPendingPatch({});
        setSyncState("synced");
        return true;
      } catch (err) {
        setSyncState("error");
        setErrorMessage(err instanceof Error ? err.message : String(err));
        void loadConfig();
        return false;
      }
    },
    [loadConfig],
  );

  const handleApplyPending = useCallback(async () => {
    if (!hasUnsavedChanges || syncState === "saving") return;
    await applyUpdate(pendingPatch);
  }, [applyUpdate, hasUnsavedChanges, pendingPatch, syncState]);

  const handleResetPending = useCallback(() => {
    if (!savedConfig) return;
    setConfig(savedConfig);
    setPendingPatch({});
    setErrorMessage(null);
  }, [savedConfig]);

  // Settings-only Theme switch: updates `lyco-settings` without overwriting Notch or Dock themes.
  const handleChangeTheme = useCallback(
    (style: NotchSurfaceStyle) => {
      stageUpdate({
        settingsTheme: style,
      });
    },
    [stageUpdate],
  );

  const handleToggleAutostart = useCallback(
    async (next: boolean) => {
      if (autostartBusy) return;
      setAutostartBusy(true);
      setErrorMessage(null);
      try {
        const confirmed = await persistAutostartEnabled(next);
        setAutostartEnabled(confirmed);
      } catch (err) {
        setErrorMessage(err instanceof Error ? err.message : String(err));
      } finally {
        setAutostartBusy(false);
      }
    },
    [autostartBusy],
  );

  const handleOpenConfigFolder = useCallback(async () => {
    setErrorMessage(null);
    try {
      await openConfigFolder();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  }, []);

  const handleOpenExternalUrl = useCallback(async (url: string) => {
    setErrorMessage(null);
    try {
      await openExternalUrl(url);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  }, []);

  const handleResetToDefaults = useCallback(async () => {
    setSyncState("saving");
    setErrorMessage(null);
    try {
      const defaults = await resetConfigToDefaults();
      setConfig(defaults);
      setSyncState("synced");
    } catch (err) {
      setSyncState("error");
      setErrorMessage(err instanceof Error ? err.message : String(err));
      void loadConfig();
    }
  }, [loadConfig]);

  const handleToggleShell = useCallback(
    async (enable: boolean) => {
      if (!moduleStatus.shellInstalled || shellTransition !== null) return;
      setErrorMessage(null);

      if (!enable) {
        setShellTransition("stopping");
        try {
          const ok = await applyUpdate({ shellEnabled: false });
          if (ok) {
            await new Promise((resolve) => window.setTimeout(resolve, 800));
            const status = await fetchModuleStatus();
            setModuleStatus(status);
            if (status.shellRunning) {
              await new Promise((resolve) => window.setTimeout(resolve, 500));
              await refreshModules();
            }
          }
        } finally {
          setShellTransition(null);
        }
        return;
      }

      setShellTransition("starting");
      try {
        const ok = await applyUpdate({ shellEnabled: true });
        if (!ok) return;

        const latest = await fetchModuleStatus();
        if (!latest.shellRunning) {
          const launched = await launchModule("shell");
          setModuleStatus(launched);
          if (!launched.shellRunning) {
            await new Promise((resolve) => window.setTimeout(resolve, 450));
            await refreshModules();
          }
        } else {
          setModuleStatus(latest);
        }
      } catch (err) {
        setErrorMessage(err instanceof Error ? err.message : String(err));
      } finally {
        setShellTransition(null);
      }
    },
    [applyUpdate, moduleStatus.shellInstalled, refreshModules, shellTransition],
  );

  const handleTitlebarMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button")) return;
    void startWindowDrag();
  };

  const getSidebarStatusDot = (segmentId: SegmentId) => {
    if (segmentId === "shell") {
      if (moduleStatus.shellInstalled && moduleStatus.shellRunning) {
        return {
          color: "bg-emerald-500",
          label: "lyco-shell installed and running",
        };
      }
      if (moduleStatus.shellInstalled) {
        return {
          color: "bg-amber-400",
          label: "lyco-shell installed (stopped)",
        };
      }
      return {
        color: "bg-zinc-500/40",
        label: "lyco-shell not installed",
      };
    }

    if (segmentId === "notch") {
      if (config.notch.enabled && moduleStatus.shellRunning) {
        return {
          color: "bg-emerald-500",
          label: "lyco-notch enabled and active",
        };
      }
      if (config.notch.enabled) {
        return {
          color: "bg-amber-400",
          label: "lyco-notch enabled (waiting for lyco-shell)",
        };
      }
      return {
        color: "bg-zinc-500/40",
        label: "lyco-notch disabled",
      };
    }

    return null;
  };

  return (
    <div
      onContextMenu={(e) => e.preventDefault()}
      className="flex h-screen w-screen flex-col overflow-hidden border border-[var(--border-card)] bg-[var(--bg-canvas)] text-[var(--text-primary)] select-none"
    >
      {/* Custom Frameless Titlebar */}
      <header
        data-tauri-drag-region
        onMouseDown={handleTitlebarMouseDown}
        className="flex h-9 shrink-0 items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--bg-sidebar)] pl-3.5"
      >
        <div
          data-tauri-drag-region
          className="pointer-events-none flex items-center gap-2.5"
        >
          <span
            aria-hidden="true"
            className="flex h-4 w-4 items-center justify-center rounded-[4px] border border-[var(--border-strong)] bg-[var(--bg-card)]"
          >
            <span className="h-1.5 w-2.5 rounded-[1px] bg-[var(--text-primary)]" />
          </span>
          <span className="text-[12px] font-medium tracking-tight text-[var(--text-primary)]">
            lyco-shell Settings
          </span>
        </div>

        <div className="flex h-full items-center">
          <button
            type="button"
            aria-label="Minimize window"
            onClick={() => void minimizeAppWindow()}
            className="flex h-full w-11 cursor-pointer items-center justify-center text-[var(--text-secondary)] transition-colors duration-100 hover:bg-[var(--bg-nav-hover)] hover:text-[var(--text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-zinc-400/70"
          >
            <Minus size={14} strokeWidth={1.75} />
          </button>
          <button
            type="button"
            aria-label="Close window"
            onClick={() => void closeAppWindow()}
            className="flex h-full w-11 cursor-pointer items-center justify-center text-[var(--text-secondary)] transition-colors duration-100 hover:bg-[#C42B1C] hover:text-white focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-zinc-400/70"
          >
            <X size={15} strokeWidth={1.75} />
          </button>
        </div>
      </header>

      {/* Main Split Layout */}
      <div className="flex min-h-0 flex-1">
        {/* Left Sidebar (~200px) */}
        <aside className="flex w-[200px] shrink-0 flex-col justify-between border-r border-[var(--border-subtle)] bg-[var(--bg-sidebar)] p-2.5">
          <nav aria-label="Settings segments" className="space-y-1">
            {SEGMENTS.map((segment) => {
              const isSegmentActive = activeSegment === segment.id;
              const hasTracker =
                isSegmentActive && segment.sections.length > 0;
              const statusDot = getSidebarStatusDot(segment.id);

              return (
                <div key={segment.id} className="space-y-1">
                  <button
                    type="button"
                    onClick={() => setActiveSegment(segment.id)}
                    aria-current={isSegmentActive ? "page" : undefined}
                    className={[
                      "relative flex h-9 w-full cursor-pointer items-center justify-between rounded-lg px-2.5 text-[13px] transition-colors duration-100",
                      "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                      isSegmentActive
                        ? "bg-[var(--bg-nav-active)] font-medium text-[var(--text-primary)]"
                        : "font-normal text-[var(--text-secondary)] hover:bg-[var(--bg-nav-hover)] hover:text-[var(--text-primary)]",
                    ].join(" ")}
                  >
                    <span className="flex items-center gap-2.5">
                      {isSegmentActive && (
                        <span
                          aria-hidden="true"
                          className="absolute left-0 h-4 w-[3px] rounded-r-full bg-[var(--accent-indicator)]"
                        />
                      )}
                      <span
                        className={
                          isSegmentActive
                            ? "text-[var(--text-primary)]"
                            : "text-[var(--text-secondary)]"
                        }
                      >
                        {SEGMENT_ICONS[segment.id]}
                      </span>
                      <span>{segment.label}</span>
                    </span>

                    {statusDot && (
                      <span
                        title={statusDot.label}
                        aria-label={statusDot.label}
                        className={`h-2 w-2 rounded-full ${statusDot.color}`}
                      />
                    )}
                  </button>

                  {/* Indented Scroll-Spy Sub-Section Tracker */}
                  {hasTracker && (
                    <div
                      role="navigation"
                      aria-label={`${segment.label} sections`}
                      className="ml-[19px] space-y-0.5 border-l border-[var(--border-card)] py-0.5 pl-2.5"
                    >
                      {segment.sections.map((section) => {
                        const isSectionActive =
                          activeSectionId === section.id;
                        return (
                          <button
                            key={section.id}
                            type="button"
                            onClick={() => scrollToSection(section.id)}
                            aria-current={
                              isSectionActive ? "location" : undefined
                            }
                            className={[
                              "relative flex h-7 w-full cursor-pointer items-center rounded-md px-2 text-left text-[12px] transition-colors duration-100",
                              "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                              isSectionActive
                                ? "bg-[var(--bg-subnav-active)] font-medium text-[var(--text-primary)]"
                                : "font-normal text-[var(--text-secondary)] hover:bg-[var(--bg-subnav-hover)] hover:text-[var(--text-primary)]",
                            ].join(" ")}
                          >
                            {isSectionActive && (
                              <span
                                aria-hidden="true"
                                className="absolute -left-[11px] h-3.5 w-[2px] rounded-full bg-[var(--accent-indicator)]"
                              />
                            )}
                            <span className="truncate">{section.label}</span>
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })}
          </nav>

          <footer className="border-t border-[var(--border-subtle)] px-1.5 pt-2.5 pb-0.5">
            <div className="flex items-center justify-between text-[11px] text-[var(--text-secondary)]">
              <span className="inline-flex items-center gap-1.5">
                <span
                  aria-hidden="true"
                  className={[
                    "h-1.5 w-1.5 rounded-full",
                    syncState === "error"
                      ? "bg-amber-400"
                      : syncState === "saving"
                        ? "bg-[var(--text-primary)]"
                        : "bg-emerald-500",
                  ].join(" ")}
                />
                <span>
                  {syncState === "saving"
                    ? "Saving…"
                    : syncState === "error"
                      ? "Sync error"
                      : "Live · config.toml"}
                </span>
              </span>
              <button
                type="button"
                aria-label="Refresh module and configuration status"
                title="Refresh status"
                onClick={() => void refreshAll()}
                className="flex h-6 w-6 cursor-pointer items-center justify-center rounded-md text-[var(--text-muted)] transition-colors duration-100 hover:bg-[var(--bg-nav-hover)] hover:text-[var(--text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <RefreshCw size={11.5} aria-hidden="true" />
              </button>
            </div>
          </footer>
        </aside>

        {/* Scrollable Right Settings Pane */}
        <main
          ref={mainScrollRef}
          className="relative flex-1 overflow-y-auto bg-[var(--bg-canvas)] px-6 py-5"
        >
          {errorMessage && (
            <div
              role="alert"
              className="mb-4 rounded-[10px] border border-[var(--border-banner-warn)] bg-[var(--bg-banner-warn)] px-3.5 py-2.5 text-[12px] text-[var(--text-banner-warn)]"
            >
              {errorMessage}
            </div>
          )}

          {activeSegment === "general" && (
            <GeneralPage
              config={config}
              moduleStatus={moduleStatus}
              shellTransition={shellTransition}
              autostartEnabled={autostartEnabled}
              autostartBusy={autostartBusy}
              saving={syncState === "saving"}
              onChangeTheme={handleChangeTheme}
              onToggleAutostart={(next) => void handleToggleAutostart(next)}
              onToggleShell={(next) => void handleToggleShell(next)}
              onReload={() => void refreshAll()}
              onOpenConfigFolder={() => void handleOpenConfigFolder()}
              onOpenExternalUrl={(url) => void handleOpenExternalUrl(url)}
              onResetToDefaults={() => void handleResetToDefaults()}
              onUpdate={stageUpdate}
            />
          )}

          {activeSegment === "shell" && (
            <ShellPage
              config={config}
              moduleStatus={moduleStatus}
              onUpdate={stageUpdate}
            />
          )}

          {activeSegment === "notch" && (
            <NotchPage
              config={config}
              moduleStatus={moduleStatus}
              onUpdate={stageUpdate}
            />
          )}

          {hasUnsavedChanges && (
            <div className="pointer-events-none sticky bottom-3 z-30 mt-4">
              <div
                role="status"
                aria-live="polite"
                className={[
                  "pointer-events-auto flex items-center justify-between gap-4 rounded-2xl border px-4 py-2.5 shadow-[0_12px_32px_rgba(0,0,0,0.45)] backdrop-blur-md",
                  activeTheme === "light"
                    ? "border-emerald-600/35 bg-white/95 text-zinc-900"
                    : "border-emerald-500/35 bg-[#0e1211]/95 text-white",
                ].join(" ")}
              >
                <span className="text-[13px] font-semibold tracking-tight">
                  You have unsaved {currentSegmentDef.label} changes.
                </span>
                <div className="flex shrink-0 items-center gap-2">
                  <button
                    type="button"
                    disabled={syncState === "saving"}
                    onClick={handleResetPending}
                    className={[
                      "inline-flex cursor-pointer items-center gap-1.5 rounded-xl border px-3.5 py-1.5 text-[12.5px] font-medium transition-colors disabled:opacity-50",
                      activeTheme === "light"
                        ? "border-zinc-300 bg-zinc-100 text-zinc-800 hover:bg-zinc-200"
                        : "border-white/15 bg-white/[0.04] text-white hover:bg-white/[0.09]",
                    ].join(" ")}
                  >
                    <RotateCcw size={13.5} strokeWidth={2} aria-hidden="true" />
                    <span>Reset</span>
                  </button>
                  <button
                    type="button"
                    disabled={syncState === "saving"}
                    onClick={() => void handleApplyPending()}
                    className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl bg-[#10C484] px-4 py-1.5 text-[12.5px] font-semibold text-[#07130f] transition-colors hover:bg-[#19d492] disabled:opacity-50"
                  >
                    <Check size={14} strokeWidth={2.4} aria-hidden="true" />
                    <span>{syncState === "saving" ? "Applying…" : "Apply"}</span>
                  </button>
                </div>
              </div>
            </div>
          )}
        </main>
      </div>
    </div>
  );
}
