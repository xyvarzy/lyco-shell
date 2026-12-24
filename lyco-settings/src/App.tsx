import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Layers,
  Minus,
  PanelTop,
  RefreshCw,
  SlidersHorizontal,
  X,
} from "lucide-react";
import { SEGMENTS, getSegmentById } from "./config/navigation";
import { useScrollSpy } from "./hooks/useScrollSpy";
import {
  closeAppWindow,
  fetchConfig,
  fetchModuleStatus,
  launchModule,
  minimizeAppWindow,
  persistConfig,
  startWindowDrag,
} from "./lib/tauri";
import { GeneralPage } from "./pages/GeneralPage";
import { NotchPage } from "./pages/NotchPage";
import { ShellPage } from "./pages/ShellPage";
import type {
  ConfigPayload,
  ModuleStatusPayload,
  SaveConfigInput,
  SegmentId,
  SettingsTheme,
} from "./types";

const THEME_STORAGE_KEY = "lyco-settings-theme";
const MODULE_POLL_INTERVAL_MS = 3000;

const SEGMENT_ICONS: Record<SegmentId, React.ReactNode> = {
  general: <SlidersHorizontal size={15} strokeWidth={1.8} />,
  shell: <Layers size={15} strokeWidth={1.8} />,
  notch: <PanelTop size={15} strokeWidth={1.8} />,
};

function readInitialTheme(): SettingsTheme {
  try {
    return localStorage.getItem(THEME_STORAGE_KEY) === "light"
      ? "light"
      : "dark";
  } catch {
    return "dark";
  }
}

export default function App() {
  const [activeSegment, setActiveSegment] = useState<SegmentId>("shell");
  const [settingsTheme, setSettingsTheme] =
    useState<SettingsTheme>(readInitialTheme);
  const [config, setConfig] = useState<ConfigPayload>({
    configPath: "config.toml",
    fileExists: false,
    shellEnabled: true,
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
      autoCollapseDelayMs: 2000,
      batteryDisplay: "icon_and_percent",
      compactDateFormat: "day_month_short",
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
  const [shellTransition, setShellTransition] = useState<
    "starting" | "stopping" | null
  >(null);
  const [launchingNotch, setLaunchingNotch] = useState(false);
  const [syncState, setSyncState] = useState<
    "loading" | "synced" | "saving" | "error"
  >("loading");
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

  // Sync Dark / Light class on root `<html>` element and persist to localStorage.
  useEffect(() => {
    const root = document.documentElement;
    root.classList.remove("dark", "light");
    root.classList.add(settingsTheme);
    try {
      localStorage.setItem(THEME_STORAGE_KEY, settingsTheme);
    } catch {
      // Ignore storage quota errors in restricted WebViews.
    }
  }, [settingsTheme]);

  const loadConfig = useCallback(async () => {
    try {
      const latest = await fetchConfig();
      setConfig(latest);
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

  const refreshAll = useCallback(async () => {
    await Promise.all([loadConfig(), refreshModules()]);
  }, [loadConfig, refreshModules]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  // Keep Settings in sync when the window regains focus.
  useEffect(() => {
    const onFocus = () => {
      void refreshAll();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refreshAll]);

  // Lightweight 3-second poll for module installed/running state.
  useEffect(() => {
    const id = window.setInterval(() => {
      if (!document.hidden) {
        void refreshModules();
      }
    }, MODULE_POLL_INTERVAL_MS);
    return () => window.clearInterval(id);
  }, [refreshModules]);

  const applyUpdate = useCallback(
    async (patch: SaveConfigInput) => {
      setConfig((prev) => ({
        ...prev,
        shellEnabled: patch.shellEnabled ?? prev.shellEnabled,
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
              expandOnHover:
                patch.notch.expandOnHover ?? prev.notch.expandOnHover,
              floatingPill:
                patch.notch.floatingPill ?? prev.notch.floatingPill,
              autoCollapseDelayMs:
                patch.notch.autoCollapseDelayMs ??
                prev.notch.autoCollapseDelayMs,
              batteryDisplay:
                patch.notch.batteryDisplay ?? prev.notch.batteryDisplay,
              compactDateFormat:
                patch.notch.compactDateFormat ?? prev.notch.compactDateFormat,
            }
          : prev.notch,
      }));
      setSyncState("saving");
      setErrorMessage(null);

      try {
        const saved = await persistConfig(patch);
        setConfig(saved);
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

  const handleToggleShell = useCallback(
    async (enable: boolean) => {
      if (!moduleStatus.shellInstalled || shellTransition !== null) return;
      setErrorMessage(null);

      if (!enable) {
        // Cooperative shutdown: write `shell_enabled = false`, wait for 500ms live-reload exit,
        // then refresh module status so UI reflects "Stopped".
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

      // Cooperative launch: write `shell_enabled = true` FIRST, then spawn `lyco-shell.exe`
      // if not already running, and refresh module status.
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

  const handleLaunchNotch = useCallback(async () => {
    setLaunchingNotch(true);
    setErrorMessage(null);
    try {
      const updated = await launchModule("notch");
      setModuleStatus(updated);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setLaunchingNotch(false);
    }
  }, []);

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
              const showSoonBadge =
                segment.badge && segment.id !== "notch";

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

                    <span className="flex items-center gap-1.5">
                      {showSoonBadge && (
                        <span className="rounded border border-[var(--border-card)] bg-[var(--bg-badge)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--text-secondary)]">
                          {segment.badge}
                        </span>
                      )}
                      {statusDot && (
                        <span
                          title={statusDot.label}
                          aria-label={statusDot.label}
                          className={`h-2 w-2 rounded-full ${statusDot.color}`}
                        />
                      )}
                    </span>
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
                    ? "Writing TOML…"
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
          className="flex-1 overflow-y-auto bg-[var(--bg-canvas)] px-6 py-5"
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
              settingsTheme={settingsTheme}
              onChangeSettingsTheme={setSettingsTheme}
              onToggleShell={(next) => void handleToggleShell(next)}
              onReload={() => void refreshAll()}
              onUpdate={(patch) => void applyUpdate(patch)}
            />
          )}

          {activeSegment === "shell" && (
            <ShellPage
              config={config}
              moduleStatus={moduleStatus}
              saving={syncState === "saving"}
              onUpdate={(patch) => void applyUpdate(patch)}
            />
          )}

          {activeSegment === "notch" && (
            <NotchPage
              config={config}
              moduleStatus={moduleStatus}
              launchingNotch={launchingNotch}
              saving={syncState === "saving"}
              onLaunchNotch={() => void handleLaunchNotch()}
              onUpdate={(patch) => void applyUpdate(patch)}
            />
          )}
        </main>
      </div>
    </div>
  );
}
