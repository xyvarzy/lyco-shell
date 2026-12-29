import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Check, Minus, RefreshCw, X } from "lucide-react";
import appIcon from "./assets/icon.png";
import { SEGMENTS, getSegmentById } from "./config/navigation";
import { useScrollSpy } from "./hooks/useScrollSpy";
import { getStrings } from "./i18n";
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
  triggerReloadNotch,
  triggerReloadShell,
} from "./lib/tauri";
import { GeneralPage } from "./pages/GeneralPage";
import { NotchPage } from "./pages/NotchPage";
import { ShellPage } from "./pages/ShellPage";
import type {
  AppLanguage,
  ConfigPayload,
  ModuleStatusPayload,
  NotchSurfaceStyle,
  SaveConfigInput,
  SegmentId,
  SettingsTheme,
} from "./types";

const MODULE_POLL_INTERVAL_MS = 3000;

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
    language: patch.language ?? prev.language,
    dockEnabled: patch.dockEnabled ?? prev.dockEnabled,
    dockTheme: patch.dockTheme ?? prev.dockTheme,
    dockMagnification: patch.dockMagnification ?? prev.dockMagnification,
    dockSize: patch.dockSize ?? prev.dockSize,
    dockVisibility: patch.dockVisibility ?? prev.dockVisibility,
    switcherScrimEnabled:
      patch.switcherScrimEnabled ?? prev.switcherScrimEnabled,
    stageManagerEnabled: patch.stageManagerEnabled ?? prev.stageManagerEnabled,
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
          lycoduckMode: patch.notch.lycoduckMode ?? prev.notch.lycoduckMode,
          homeAnimationEnabled:
            patch.notch.homeAnimationEnabled ?? prev.notch.homeAnimationEnabled,
          homeNickname: patch.notch.homeNickname ?? prev.notch.homeNickname,
          notchLanguage: patch.notch.notchLanguage ?? prev.notch.notchLanguage,
          geminiApiKey: patch.notch.geminiApiKey ?? prev.notch.geminiApiKey,
          calendarIcsUrl:
            patch.notch.calendarIcsUrl ?? prev.notch.calendarIcsUrl,
          monitorMode: patch.notch.monitorMode ?? prev.notch.monitorMode,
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
    language: "en",
    dockEnabled: true,
    dockTheme: "dark",
    dockMagnification: 50,
    dockSize: "small",
    dockVisibility: "always_show",
    switcherScrimEnabled: true,
    stageManagerEnabled: false,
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
  const [pendingReloadShell, setPendingReloadShell] = useState(false);
  const [pendingReloadNotch, setPendingReloadNotch] = useState(false);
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

  // Actual rendered theme & UI language follow savedConfig so changes only take effect on Apply.
  const activeTheme = resolveThemeClass(
    (savedConfig ?? config).settingsTheme,
  );
  const appliedLanguage: AppLanguage =
    (savedConfig ?? config).language === "id" ? "id" : "en";
  const draftLanguage: AppLanguage = config.language === "id" ? "id" : "en";
  const t = useMemo(() => getStrings(appliedLanguage), [appliedLanguage]);

  // Sync Pitch Black / Dark / Light class on root `<html>` element with savedConfig.
  useEffect(() => {
    const root = document.documentElement;
    root.classList.remove("pitch", "dark", "light");
    root.classList.add(activeTheme);
  }, [activeTheme]);

  const hasConfigChanges = useMemo(() => {
    if (!savedConfig) return false;
    return JSON.stringify(config) !== JSON.stringify(savedConfig);
  }, [config, savedConfig]);

  const hasUnsavedChanges =
    hasConfigChanges || pendingReloadShell || pendingReloadNotch;

  const loadConfig = useCallback(async () => {
    try {
      const latest = await fetchConfig();
      setConfig(latest);
      setSavedConfig(latest);
      setPendingPatch({});
      setPendingReloadShell(false);
      setPendingReloadNotch(false);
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
    const patchToApply = pendingPatch;
    const shellToggle = patchToApply.shellEnabled;
    const doReloadShell = pendingReloadShell;
    const doReloadNotch = pendingReloadNotch;

    if (shellToggle === false) {
      setShellTransition("stopping");
    } else if (shellToggle === true) {
      setShellTransition("starting");
    }

    try {
      let ok = true;
      if (hasConfigChanges) {
        ok = await applyUpdate(patchToApply);
      }
      if (!ok) return;

      if (doReloadShell) {
        await triggerReloadShell();
      } else if (doReloadNotch) {
        await triggerReloadNotch();
      }
      setPendingReloadShell(false);
      setPendingReloadNotch(false);

      if (shellToggle === undefined) return;

      if (!shellToggle) {
        await new Promise((resolve) => window.setTimeout(resolve, 800));
        const status = await fetchModuleStatus();
        setModuleStatus(status);
        if (status.shellRunning) {
          await new Promise((resolve) => window.setTimeout(resolve, 500));
          await refreshModules();
        }
      } else {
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
      }
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      if (shellToggle !== undefined) {
        setShellTransition(null);
      }
    }
  }, [
    applyUpdate,
    hasConfigChanges,
    hasUnsavedChanges,
    pendingPatch,
    pendingReloadNotch,
    pendingReloadShell,
    refreshModules,
    syncState,
  ]);

  const handleResetPending = useCallback(() => {
    if (savedConfig) {
      setConfig(savedConfig);
    }
    setPendingPatch({});
    setPendingReloadShell(false);
    setPendingReloadNotch(false);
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

  const handleChangeLanguage = useCallback(
    (next: AppLanguage) => {
      stageUpdate({ language: next });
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
      setSavedConfig(defaults);
      setPendingPatch({});
      setSyncState("synced");
    } catch (err) {
      setSyncState("error");
      setErrorMessage(err instanceof Error ? err.message : String(err));
      void loadConfig();
    }
  }, [loadConfig]);

  // Keep shellEnabled strictly as a draft change until the user clicks Apply.
  const handleToggleShell = useCallback(
    (enable: boolean) => {
      if (!moduleStatus.shellInstalled || shellTransition !== null) return;
      stageUpdate({ shellEnabled: enable });
    },
    [moduleStatus.shellInstalled, shellTransition, stageUpdate],
  );

  const handleTitlebarMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button")) return;
    void startWindowDrag();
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
          className="pointer-events-none flex items-center gap-2"
        >
          <img
            src={appIcon}
            alt=""
            aria-hidden="true"
            className="h-5 w-5 shrink-0 rounded-[4px] object-contain"
          />
          <span className="text-[12px] font-medium tracking-tight text-[var(--text-primary)]">
            {t.app.title}
          </span>
        </div>

        <div className="flex h-full items-center">
          <button
            type="button"
            aria-label={t.app.minimize}
            onClick={() => void minimizeAppWindow()}
            className="flex h-full w-11 cursor-pointer items-center justify-center text-[var(--text-secondary)] transition-colors duration-100 hover:bg-[var(--bg-nav-hover)] hover:text-[var(--text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-zinc-400/70"
          >
            <Minus size={14} strokeWidth={1.75} />
          </button>
          <button
            type="button"
            aria-label={t.app.close}
            onClick={() => void closeAppWindow()}
            className="flex h-full w-11 cursor-pointer items-center justify-center text-[var(--text-secondary)] transition-colors duration-100 hover:bg-[#C42B1C] hover:text-white focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-zinc-400/70"
          >
            <X size={15} strokeWidth={1.75} />
          </button>
        </div>
      </header>

      {/* Main Split Layout */}
      <div className="flex min-h-0 flex-1">
        {/* Left Sidebar (~192px) */}
        <aside className="flex w-[192px] shrink-0 flex-col justify-between border-r border-[var(--border-subtle)] bg-[var(--bg-sidebar)] px-2.5 py-3">
          <nav aria-label={t.app.navAria} className="space-y-1">
            {SEGMENTS.map((segment) => {
              const isSegmentActive = activeSegment === segment.id;
              const hasTracker =
                isSegmentActive && segment.sections.length > 0;
              const segStrings = t.nav[segment.id];

              return (
                <div key={segment.id} className="space-y-0.5">
                  <button
                    type="button"
                    onClick={() => setActiveSegment(segment.id)}
                    aria-current={isSegmentActive ? "page" : undefined}
                    className={[
                      "relative flex h-8 w-full cursor-pointer items-center rounded-md px-3 text-left text-[13px] transition-colors duration-100",
                      "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                      isSegmentActive
                        ? "font-medium text-[var(--text-primary)]"
                        : "font-normal text-[var(--text-secondary)] hover:bg-[var(--bg-nav-hover)] hover:text-[var(--text-primary)]",
                    ].join(" ")}
                  >
                    {isSegmentActive && (
                      <span
                        aria-hidden="true"
                        className="absolute left-0 h-3.5 w-[2px] rounded-full bg-[var(--accent-indicator)]"
                      />
                    )}
                    <span>{segStrings.label}</span>
                  </button>

                  {/* Indented Scroll-Spy Sub-Section Tracker */}
                  {hasTracker && (
                    <div
                      role="navigation"
                      aria-label={`${segStrings.label} ${t.app.sectionsAriaSuffix}`}
                      className="ml-3 space-y-0.5 border-l border-[var(--border-subtle)] py-0.5 pl-2.5"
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
                              "relative flex h-[26px] w-full cursor-pointer items-center rounded px-1.5 text-left text-[12px] transition-colors duration-100",
                              "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                              isSectionActive
                                ? "font-medium text-[var(--text-primary)]"
                                : "font-normal text-[var(--text-muted)] hover:text-[var(--text-secondary)]",
                            ].join(" ")}
                          >
                            {isSectionActive && (
                              <span
                                aria-hidden="true"
                                className="absolute -left-[11px] h-3 w-[2px] rounded-full bg-[var(--accent-indicator)]"
                              />
                            )}
                            <span className="truncate">
                              {segStrings.sections[section.id] ?? section.label}
                            </span>
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })}
          </nav>

          <footer className="border-t border-[var(--border-subtle)] pt-2">
            <div className="flex items-center justify-between px-1">
              <button
                type="button"
                aria-label={t.app.refreshTitle}
                title={t.app.refreshTitle}
                onClick={() => void refreshAll()}
                className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md px-2 text-[11.5px] text-[var(--text-muted)] transition-colors duration-100 hover:bg-[var(--bg-nav-hover)] hover:text-[var(--text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <RefreshCw size={11.5} aria-hidden="true" />
                <span>{t.general.reload}</span>
              </button>
              {syncState === "error" && (
                <span className="text-[10.5px] text-amber-400">
                  {t.app.syncErrorStatus}
                </span>
              )}
              {syncState === "saving" && (
                <span className="text-[10.5px] text-[var(--text-muted)]">
                  {t.app.savingStatus}
                </span>
              )}
            </div>
          </footer>
        </aside>

        {/* Scrollable Right Settings Pane */}
        <main
          ref={mainScrollRef}
          className="relative flex-1 overflow-y-auto bg-[var(--bg-canvas)] px-8 py-6"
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
              savedShellEnabled={(savedConfig ?? config).shellEnabled}
              pendingReloadShell={pendingReloadShell}
              moduleStatus={moduleStatus}
              shellTransition={shellTransition}
              autostartEnabled={autostartEnabled}
              autostartBusy={autostartBusy}
              saving={syncState === "saving"}
              language={draftLanguage}
              strings={t}
              onChangeTheme={handleChangeTheme}
              onChangeLanguage={handleChangeLanguage}
              onToggleAutostart={(next) => void handleToggleAutostart(next)}
              onToggleShell={(next) => void handleToggleShell(next)}
              onTogglePendingReloadShell={() =>
                setPendingReloadShell((prev) => !prev)
              }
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
              strings={t}
              onUpdate={stageUpdate}
            />
          )}

          {activeSegment === "notch" && (
            <NotchPage
              config={config}
              savedNotchEnabled={(savedConfig ?? config).notch.enabled}
              pendingReloadNotch={pendingReloadNotch}
              moduleStatus={moduleStatus}
              strings={t}
              onTogglePendingReloadNotch={() =>
                setPendingReloadNotch((prev) => !prev)
              }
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
                  {t.app.unsavedBanner(t.nav[currentSegmentDef.id].label)}
                </span>
                <div className="flex shrink-0 items-center gap-2">
                  <button
                    type="button"
                    disabled={syncState === "saving"}
                    onClick={handleResetPending}
                    className={[
                      "inline-flex cursor-pointer items-center gap-1.5 rounded-xl border px-3.5 py-1.5 text-[12.5px] font-medium transition-colors disabled:opacity-50",
                      activeTheme === "light"
                        ? "border-red-500/35 bg-red-50 text-red-700 hover:bg-red-100"
                        : "border-red-500/35 bg-red-500/12 text-red-400 hover:bg-red-500/20 hover:text-red-300",
                    ].join(" ")}
                  >
                    <X size={13.5} strokeWidth={2.2} aria-hidden="true" />
                    <span>{t.app.cancel}</span>
                  </button>
                  <button
                    type="button"
                    disabled={syncState === "saving"}
                    onClick={() => void handleApplyPending()}
                    className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl bg-[#10C484] px-4 py-1.5 text-[12.5px] font-semibold text-[#07130f] transition-colors hover:bg-[#19d492] disabled:opacity-50"
                  >
                    <Check size={14} strokeWidth={2.4} aria-hidden="true" />
                    <span>
                      {syncState === "saving" ? t.app.applying : t.app.apply}
                    </span>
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
