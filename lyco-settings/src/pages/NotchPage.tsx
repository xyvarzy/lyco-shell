import { useEffect, useId, useMemo, useState } from "react";
import {
  AppWindow,
  Check,
  CheckSquare,
  Eye,
  Maximize2,
  MousePointerClick,
  PanelTop,
  RotateCcw,
  Square,
} from "lucide-react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type {
  BatteryDisplayMode,
  CompactDateFormat,
  ConfigPayload,
  ModuleStatusPayload,
  SaveConfigInput,
} from "../types";

const NOTCH_SIZES = [
  { value: "auto", label: "Auto" },
  { value: "100", label: "100%" },
  { value: "115", label: "115%" },
  { value: "130", label: "130%" },
  { value: "150", label: "150%" },
] as const;

const NOTCH_THEMES = [
  { value: "pitch", label: "Pitch Black" },
  { value: "dark", label: "Dark" },
  { value: "acrylic", label: "Acrylic" },
] as const;

const COLLAPSE_DELAYS = [
  { value: "0", label: "Instant" },
  { value: "1000", label: "1s" },
  { value: "2000", label: "2s" },
] as const;

const BATTERY_DISPLAY_OPTIONS: readonly {
  value: BatteryDisplayMode;
  label: string;
}[] = [
  { value: "icon", label: "Icon" },
  { value: "percent", label: "Percent" },
  { value: "icon_and_percent", label: "Both" },
];

const COMPACT_DATE_OPTIONS: readonly {
  value: CompactDateFormat;
  label: string;
}[] = [
  { value: "day_month_short", label: "23 Dec" },
  { value: "day_month_numeric", label: "23/12" },
];

interface NotchDraft {
  enabled: boolean;
  autoHideMaximized: boolean;
  autoHideFullscreen: boolean;
  allowHoverOnFullscreen: boolean;
  showBarOnFullscreen: boolean;
  expandOnHover: boolean;
  floatingPill: boolean;
  autoCollapseDelayMs: number;
  batteryDisplay: BatteryDisplayMode;
  compactDateFormat: CompactDateFormat;
}

function notchDraftFromConfig(notch: ConfigPayload["notch"]): NotchDraft {
  const allowHover = notch.allowHoverOnFullscreen ?? false;
  return {
    enabled: notch.enabled,
    autoHideMaximized: notch.autoHideMaximized ?? true,
    autoHideFullscreen: notch.autoHideFullscreen,
    allowHoverOnFullscreen: allowHover,
    showBarOnFullscreen: allowHover ? (notch.showBarOnFullscreen ?? false) : false,
    expandOnHover: notch.expandOnHover ?? true,
    floatingPill: notch.floatingPill ?? false,
    autoCollapseDelayMs: notch.autoCollapseDelayMs ?? 2000,
    batteryDisplay: notch.batteryDisplay ?? "icon_and_percent",
    compactDateFormat: notch.compactDateFormat ?? "day_month_short",
  };
}

function draftsEqual(a: NotchDraft, b: NotchDraft): boolean {
  return (
    a.enabled === b.enabled &&
    a.autoHideMaximized === b.autoHideMaximized &&
    a.autoHideFullscreen === b.autoHideFullscreen &&
    a.allowHoverOnFullscreen === b.allowHoverOnFullscreen &&
    a.showBarOnFullscreen === b.showBarOnFullscreen &&
    a.expandOnHover === b.expandOnHover &&
    a.floatingPill === b.floatingPill &&
    a.autoCollapseDelayMs === b.autoCollapseDelayMs &&
    a.batteryDisplay === b.batteryDisplay &&
    a.compactDateFormat === b.compactDateFormat
  );
}

interface NotchPageProps {
  config: ConfigPayload;
  moduleStatus: ModuleStatusPayload;
  launchingNotch: boolean;
  saving?: boolean;
  onLaunchNotch: () => void;
  onUpdate: (patch: SaveConfigInput) => void;
}

export function NotchPage({
  config,
  moduleStatus,
  saving = false,
  onUpdate,
}: NotchPageProps) {
  const enableNotchLabelId = useId();
  const autoHideMaxLabelId = useId();
  const autoHideFsTopLabelId = useId();
  const allowHoverFsLabelId = useId();
  const showBarFsLabelId = useId();
  const minimalLabelId = useId();
  const rimLabelId = useId();
  const hideFullscreenLabelId = useId();
  const hoverExpandLabelId = useId();
  const floatingPillLabelId = useId();
  const todoEnabledLabelId = useId();
  const todoBadgeLabelId = useId();

  // Preview state for Phase 2 / Phase 3 controls.
  const [size, setSize] =
    useState<(typeof NOTCH_SIZES)[number]["value"]>("auto");
  const [minimalNotch, setMinimalNotch] = useState(false);
  const [surfaceTheme, setSurfaceTheme] =
    useState<(typeof NOTCH_THEMES)[number]["value"]>("pitch");
  const [borderRim, setBorderRim] = useState(true);
  const [todoEnabled, setTodoEnabled] = useState(true);
  const [todoBadge, setTodoBadge] = useState(false);

  const savedDraft = useMemo(
    () => notchDraftFromConfig(config.notch),
    [config.notch],
  );
  const [draft, setDraft] = useState<NotchDraft>(savedDraft);

  // Sync draft whenever `config.notch` is refreshed from disk or after Apply succeeds.
  useEffect(() => {
    setDraft(savedDraft);
  }, [savedDraft]);

  const isDirty = !draftsEqual(draft, savedDraft);

  const patchDraft = (patch: Partial<NotchDraft>) => {
    setDraft((prev) => {
      const next = { ...prev, ...patch };
      if (!next.allowHoverOnFullscreen) {
        next.showBarOnFullscreen = false;
      }
      return next;
    });
  };

  const handleApply = () => {
    if (!isDirty || saving) return;
    onUpdate({ notch: draft });
  };

  const handleReset = () => {
    if (!isDirty || saving) return;
    setDraft(savedDraft);
  };

  const notchEnabled = draft.enabled;
  const autoHideMaximized = draft.autoHideMaximized;
  const autoHideFullscreen = draft.autoHideFullscreen;
  const allowHoverOnFullscreen = draft.allowHoverOnFullscreen;
  const showBarOnFullscreen = allowHoverOnFullscreen
    ? draft.showBarOnFullscreen
    : false;
  const expandOnHover = draft.expandOnHover;
  const floatingPill = draft.floatingPill;
  const collapseDelay: (typeof COLLAPSE_DELAYS)[number]["value"] =
    draft.autoCollapseDelayMs <= 0
      ? "0"
      : draft.autoCollapseDelayMs <= 1500
        ? "1000"
        : "2000";
  const batteryDisplay = draft.batteryDisplay;
  const compactDateFormat = draft.compactDateFormat;
  const showBarControlDisabled =
    !notchEnabled || !autoHideFullscreen || !allowHoverOnFullscreen;
  const notchActive = savedDraft.enabled && moduleStatus.shellRunning;
  const previewLocked = true;

  return (
    <div className="space-y-6 pb-8">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="text-[18px] font-semibold tracking-tight text-[var(--text-primary)]">
              Notch (Dynamic Island)
            </h1>
            {notchActive ? (
              <span className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-0.5 text-[11px] font-medium text-emerald-500">
                <span
                  aria-hidden="true"
                  className="h-1.5 w-1.5 rounded-full bg-emerald-500"
                />
                Active
              </span>
            ) : savedDraft.enabled ? (
              <span className="rounded-full border border-[var(--border-card)] bg-[var(--bg-badge)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-secondary)]">
                Enabled (Shell Stopped)
              </span>
            ) : (
              <span className="rounded-full border border-[var(--border-card)] bg-[var(--bg-badge)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-secondary)]">
                Disabled
              </span>
            )}
          </div>
          <p className="mt-0.5 text-[12.5px] text-[var(--text-secondary)]">
            Top-edge DirectComposition media &amp; interactive capsule integrated
            inside <code className="font-mono">lyco-shell</code>.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={!isDirty || saving}
            onClick={handleReset}
            className={[
              "inline-flex h-8 items-center gap-1.5 rounded-lg border px-3 text-[12px] font-medium transition-colors duration-100",
              isDirty && !saving
                ? "cursor-pointer border-[var(--border-card)] bg-[var(--bg-card)] text-[var(--text-primary)] hover:bg-[var(--bg-nav-hover)]"
                : "cursor-not-allowed border-[var(--border-subtle)] bg-transparent text-[var(--text-muted)] opacity-50",
            ].join(" ")}
          >
            <RotateCcw size={12.5} aria-hidden="true" />
            Reset
          </button>
          <button
            type="button"
            disabled={!isDirty || saving}
            onClick={handleApply}
            className={[
              "inline-flex h-8 items-center gap-1.5 rounded-lg px-3.5 text-[12px] font-semibold transition-all duration-100",
              isDirty && !saving
                ? "cursor-pointer bg-emerald-500 text-zinc-950 shadow-sm hover:bg-emerald-400"
                : "cursor-not-allowed border border-[var(--border-subtle)] bg-[var(--bg-badge)] text-[var(--text-muted)] opacity-60",
            ].join(" ")}
          >
            <Check size={13} strokeWidth={2.4} aria-hidden="true" />
            {saving ? "Applying…" : "Apply"}
          </button>
        </div>
      </div>

      {/* Live MVP Card: Notch (Dynamic Island) */}
      <SettingCard>
        <div className="flex items-start justify-between gap-4 px-4 py-3.5">
          <div className="flex items-start gap-3">
            <PanelTop
              size={16}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div className="min-w-0">
              <div
                id={enableNotchLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Enable lyco-notch
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Display the top-center OLED capsule with spring transitions and
                Windows SMTC media playback controls.
              </p>
            </div>
          </div>

          <div className="pt-0.5">
            <ToggleSwitch
              id="enable-notch-switch"
              labelledBy={enableNotchLabelId}
              checked={notchEnabled}
              onChange={(next) => patchDraft({ enabled: next })}
            />
          </div>
        </div>

        <div className="flex items-start justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5">
          <div className="flex items-start gap-3">
            <AppWindow
              size={15}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div className="min-w-0">
              <div
                id={autoHideMaxLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Shrink on Maximized Windows
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Collapse the notch into a slim top-edge peek bar when a standard
                application window is maximized (hover to reveal).
              </p>
            </div>
          </div>

          <div className="pt-0.5">
            <ToggleSwitch
              id="notch-autohide-maximized-switch"
              labelledBy={autoHideMaxLabelId}
              checked={autoHideMaximized}
              disabled={!notchEnabled}
              onChange={(next) => patchDraft({ autoHideMaximized: next })}
            />
          </div>
        </div>

        <div className="flex items-start justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5">
          <div className="flex items-start gap-3">
            <Maximize2
              size={15}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div className="min-w-0">
              <div
                id={autoHideFsTopLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Auto-hide in Fullscreen
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Automatically retract the notch when fullscreen games, videos,
                or presentations occupy the target monitor.
              </p>
            </div>
          </div>

          <div className="pt-0.5">
            <ToggleSwitch
              id="notch-autohide-fullscreen-switch"
              labelledBy={autoHideFsTopLabelId}
              checked={autoHideFullscreen}
              disabled={!notchEnabled}
              onChange={(next) => patchDraft({ autoHideFullscreen: next })}
            />
          </div>
        </div>

        <div
          className={[
            "flex items-start justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5",
            !notchEnabled || !autoHideFullscreen ? "opacity-50" : "",
          ].join(" ")}
        >
          <div className="flex items-start gap-3">
            <MousePointerClick
              size={15}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div className="min-w-0">
              <div
                id={allowHoverFsLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Allow Hover on Fullscreen
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Keep a slim top-center hover trigger active during true
                fullscreen apps. Turn off for zero-interference gaming.
              </p>
            </div>
          </div>

          <div className="pt-0.5">
            <ToggleSwitch
              id="notch-allow-hover-fullscreen-switch"
              labelledBy={allowHoverFsLabelId}
              checked={allowHoverOnFullscreen}
              disabled={!notchEnabled || !autoHideFullscreen}
              onChange={(next) =>
                patchDraft(
                  next
                    ? { allowHoverOnFullscreen: true }
                    : {
                        allowHoverOnFullscreen: false,
                        showBarOnFullscreen: false,
                      },
                )
              }
            />
          </div>
        </div>

        <div
          aria-disabled={showBarControlDisabled}
          className={[
            "flex items-start justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5 pl-9",
            showBarControlDisabled ? "opacity-50" : "",
          ].join(" ")}
        >
          <div className="flex items-start gap-3">
            <Eye
              size={15}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div className="min-w-0">
              <div
                id={showBarFsLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Show Peek Bar on Fullscreen
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Render the subtle white top handle during true fullscreen apps
                (requires Allow Hover on Fullscreen).
              </p>
            </div>
          </div>

          <div className="pt-0.5">
            <ToggleSwitch
              id="notch-show-bar-fullscreen-switch"
              labelledBy={showBarFsLabelId}
              checked={showBarOnFullscreen}
              disabled={showBarControlDisabled}
              onChange={(next) => patchDraft({ showBarOnFullscreen: next })}
            />
          </div>
        </div>
      </SettingCard>

      {/* Section 1: Layout & Size */}
      <section
        id="notch-layout-size"
        aria-disabled={previewLocked}
        className="scroll-mt-5 space-y-2.5 opacity-60"
      >
        <SectionTitle title="Layout & Size" badge="Preview" />
        <SettingCard>
          <div className="p-4">
            <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
              Size
            </div>
            <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
              Scale the top notch capsule relative to your primary display DPI.
            </p>
            <div className="mt-3">
              <SegmentedControl
                ariaLabel="Notch Size"
                options={NOTCH_SIZES}
                value={size}
                disabled={previewLocked}
                onChange={setSize}
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={minimalLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Minimal notch
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Collapse into a slim idle capsule until hovered or triggered by
                active media or timers.
              </p>
            </div>
            <ToggleSwitch
              id="notch-minimal-switch"
              labelledBy={minimalLabelId}
              checked={minimalNotch}
              disabled={previewLocked}
              onChange={setMinimalNotch}
            />
          </div>
        </SettingCard>
      </section>

      {/* Section 2: Appearance */}
      <section
        id="notch-appearance"
        aria-disabled={previewLocked}
        className="scroll-mt-5 space-y-2.5 opacity-60"
      >
        <SectionTitle title="Appearance" badge="Preview" />
        <SettingCard>
          <div className="p-4">
            <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
              Surface Style
            </div>
            <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
              Choose between pure OLED pitch black or translucent monochrome
              surface finishes.
            </p>
            <div className="mt-3">
              <SegmentedControl
                ariaLabel="Notch Surface Style"
                options={NOTCH_THEMES}
                value={surfaceTheme}
                disabled={previewLocked}
                onChange={setSurfaceTheme}
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={rimLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Subtle border rim
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Draw a 1px soft hairline around the notch contour for visibility
                against dark window titlebars.
              </p>
            </div>
            <ToggleSwitch
              id="notch-rim-switch"
              labelledBy={rimLabelId}
              checked={borderRim}
              disabled={previewLocked}
              onChange={setBorderRim}
            />
          </div>
        </SettingCard>
      </section>

      {/* Section 3: Floating & Behavior */}
      <section
        id="notch-floating-behavior"
        className="scroll-mt-5 space-y-2.5"
      >
        <SectionTitle title="Floating & Behavior" />
        <SettingCard>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={hideFullscreenLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Hide in full screen
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Automatically retract the notch while fullscreen games or video
                players occupy the target monitor.
              </p>
            </div>
            <ToggleSwitch
              id="notch-fullscreen-switch"
              labelledBy={hideFullscreenLabelId}
              checked={autoHideFullscreen}
              disabled={!notchEnabled}
              onChange={(next) => patchDraft({ autoHideFullscreen: next })}
            />
          </div>

          <div className="flex items-center justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5">
            <div>
              <div
                id={hoverExpandLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Expand on hover
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Smoothly expand the tray widget when the cursor rests on the top
                notch capsule. Turn off to open on click instead.
              </p>
            </div>
            <ToggleSwitch
              id="notch-hover-expand-switch"
              labelledBy={hoverExpandLabelId}
              checked={expandOnHover}
              disabled={!notchEnabled}
              onChange={(next) => patchDraft({ expandOnHover: next })}
            />
          </div>

          <div className="flex items-center justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5">
            <div>
              <div
                id={floatingPillLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Floating detached pill
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Detach the capsule slightly from the top bezel for a Dynamic
                Island-style floating silhouette.
              </p>
            </div>
            <ToggleSwitch
              id="notch-floating-pill-switch"
              labelledBy={floatingPillLabelId}
              checked={floatingPill}
              disabled={!notchEnabled}
              onChange={(next) => patchDraft({ floatingPill: next })}
            />
          </div>

          <div className="flex items-center justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Auto-collapse delay
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Delay before returning to compact mode after pointer leaves.
              </p>
            </div>
            <div className="w-[196px] shrink-0">
              <SegmentedControl
                ariaLabel="Auto-collapse delay"
                options={COLLAPSE_DELAYS}
                value={collapseDelay}
                disabled={!notchEnabled}
                onChange={(next) =>
                  patchDraft({ autoCollapseDelayMs: Number(next) })
                }
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Battery display
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Choose how battery status is shown in compact mode and the hover
                status strip.
              </p>
            </div>
            <div className="w-[216px] shrink-0">
              <SegmentedControl
                ariaLabel="Battery display"
                options={BATTERY_DISPLAY_OPTIONS}
                value={batteryDisplay}
                disabled={!notchEnabled}
                onChange={(next) => patchDraft({ batteryDisplay: next })}
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 border-t border-[var(--border-subtle)] px-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Idle date format
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Short date format shown on the left side of the idle compact
                capsule.
              </p>
            </div>
            <div className="w-[168px] shrink-0">
              <SegmentedControl
                ariaLabel="Idle date format"
                options={COMPACT_DATE_OPTIONS}
                value={compactDateFormat}
                disabled={!notchEnabled}
                onChange={(next) => patchDraft({ compactDateFormat: next })}
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Section 4: Todo List */}
      <section
        id="notch-todo-list"
        aria-disabled={previewLocked}
        className="scroll-mt-5 space-y-2.5 opacity-60"
      >
        <SectionTitle title="Todo List" badge="Preview" />
        <SettingCard>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={todoEnabledLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Enable quick checklist in notch
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Pin a lightweight local task list inside the expanded notch tray
                for one-click checkoffs.
              </p>
            </div>
            <ToggleSwitch
              id="notch-todo-enabled-switch"
              labelledBy={todoEnabledLabelId}
              checked={todoEnabled}
              disabled={previewLocked}
              onChange={setTodoEnabled}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={todoBadgeLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Show remaining count badge
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Display a subtle monochrome counter in the collapsed capsule
                when tasks remain open.
              </p>
            </div>
            <ToggleSwitch
              id="notch-todo-badge-switch"
              labelledBy={todoBadgeLabelId}
              checked={todoBadge}
              disabled={previewLocked}
              onChange={setTodoBadge}
            />
          </div>

          <div
            data-sample="true"
            className="space-y-2 bg-[var(--bg-card-subtle)] px-4 py-3 text-[12px] text-[var(--text-muted)]"
          >
            <div className="text-[11px] font-medium uppercase tracking-wider text-[var(--text-muted)]">
              Sample checklist preview
            </div>
            <div className="flex items-center gap-2">
              <CheckSquare size={13} aria-hidden="true" />
              <span className="line-through">
                Wire live config.toml reload
              </span>
            </div>
            <div className="flex items-center gap-2 text-[var(--text-secondary)]">
              <Square size={13} aria-hidden="true" />
              <span>Integrate lyco-notch DirectComposition surface</span>
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Sticky Bottom Apply Bar when unsaved changes exist */}
      {isDirty && (
        <div className="sticky bottom-3 z-20 flex items-center justify-between gap-4 rounded-xl border border-emerald-500/30 bg-[var(--bg-card)]/95 px-4 py-2.5 shadow-lg backdrop-blur-md">
          <span className="text-[12.5px] font-medium text-[var(--text-primary)]">
            You have unsaved Notch changes.
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={saving}
              onClick={handleReset}
              className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border-card)] bg-[var(--bg-canvas)] px-3 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:bg-[var(--bg-nav-hover)] disabled:cursor-not-allowed disabled:opacity-50"
            >
              <RotateCcw size={12.5} aria-hidden="true" />
              Reset
            </button>
            <button
              type="button"
              disabled={saving}
              onClick={handleApply}
              className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg bg-emerald-500 px-3.5 text-[12px] font-semibold text-zinc-950 shadow-sm transition-colors duration-100 hover:bg-emerald-400 disabled:cursor-not-allowed disabled:opacity-50"
            >
              <Check size={13} strokeWidth={2.4} aria-hidden="true" />
              {saving ? "Applying…" : "Apply"}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
