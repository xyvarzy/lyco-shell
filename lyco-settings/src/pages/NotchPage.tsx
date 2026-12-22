import { useId, useState } from "react";
import {
  AppWindow,
  CheckSquare,
  Eye,
  Maximize2,
  MousePointerClick,
  PanelTop,
  Square,
} from "lucide-react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type {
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
  { value: "1s", label: "1s" },
  { value: "2s", label: "2s" },
  { value: "4s", label: "4s" },
] as const;

interface NotchPageProps {
  config: ConfigPayload;
  moduleStatus: ModuleStatusPayload;
  launchingNotch: boolean;
  onLaunchNotch: () => void;
  onUpdate: (patch: SaveConfigInput) => void;
}

export function NotchPage({
  config,
  moduleStatus,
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
  const [hoverExpand, setHoverExpand] = useState(true);
  const [floatingPill, setFloatingPill] = useState(false);
  const [collapseDelay, setCollapseDelay] =
    useState<(typeof COLLAPSE_DELAYS)[number]["value"]>("2s");
  const [todoEnabled, setTodoEnabled] = useState(true);
  const [todoBadge, setTodoBadge] = useState(false);

  const notchEnabled = config.notch.enabled;
  const autoHideMaximized = config.notch.autoHideMaximized ?? true;
  const autoHideFullscreen = config.notch.autoHideFullscreen;
  const allowHoverOnFullscreen = config.notch.allowHoverOnFullscreen ?? false;
  const showBarOnFullscreen = allowHoverOnFullscreen
    ? (config.notch.showBarOnFullscreen ?? false)
    : false;
  const showBarControlDisabled =
    !notchEnabled || !autoHideFullscreen || !allowHoverOnFullscreen;
  const notchActive = notchEnabled && moduleStatus.shellRunning;
  const previewLocked = true;

  return (
    <div className="space-y-6 pb-8">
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
          ) : notchEnabled ? (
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
              onChange={(next) => onUpdate({ notch: { enabled: next } })}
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
              onChange={(next) =>
                onUpdate({ notch: { autoHideMaximized: next } })
              }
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
              onChange={(next) =>
                onUpdate({ notch: { autoHideFullscreen: next } })
              }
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
                onUpdate({
                  notch: next
                    ? { allowHoverOnFullscreen: true }
                    : {
                        allowHoverOnFullscreen: false,
                        showBarOnFullscreen: false,
                      },
                })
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
              onChange={(next) =>
                onUpdate({ notch: { showBarOnFullscreen: next } })
              }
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
              onChange={(next) =>
                onUpdate({ notch: { autoHideFullscreen: next } })
              }
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5 opacity-60">
            <div>
              <div
                id={hoverExpandLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Expand on hover
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Smoothly expand the tray widget when the cursor rests on the top
                notch capsule.
              </p>
            </div>
            <ToggleSwitch
              id="notch-hover-expand-switch"
              labelledBy={hoverExpandLabelId}
              checked={hoverExpand}
              disabled={previewLocked}
              onChange={setHoverExpand}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5 opacity-60">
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
              disabled={previewLocked}
              onChange={setFloatingPill}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5 opacity-60">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Auto-collapse delay
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Delay before returning to compact mode after pointer leaves.
              </p>
            </div>
            <div className="w-[168px] shrink-0">
              <SegmentedControl
                ariaLabel="Auto-collapse delay"
                options={COLLAPSE_DELAYS}
                value={collapseDelay}
                disabled={previewLocked}
                onChange={setCollapseDelay}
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
    </div>
  );
}
