import { useId, useState } from "react";
import { AlertCircle, CheckSquare, Power, Square } from "lucide-react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type { ModuleStatusPayload } from "../types";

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
  moduleStatus: ModuleStatusPayload;
  launchingNotch: boolean;
  onLaunchNotch: () => void;
}

export function NotchPage({
  moduleStatus,
  launchingNotch,
  onLaunchNotch,
}: NotchPageProps) {
  const enableNotchLabelId = useId();
  const minimalLabelId = useId();
  const rimLabelId = useId();
  const hideFullscreenLabelId = useId();
  const hoverExpandLabelId = useId();
  const floatingPillLabelId = useId();
  const todoEnabledLabelId = useId();
  const todoBadgeLabelId = useId();

  // Local state ready for future `lyco-notch` config persistence once installed.
  const [size, setSize] = useState<(typeof NOTCH_SIZES)[number]["value"]>("auto");
  const [minimalNotch, setMinimalNotch] = useState(false);
  const [surfaceTheme, setSurfaceTheme] =
    useState<(typeof NOTCH_THEMES)[number]["value"]>("pitch");
  const [borderRim, setBorderRim] = useState(true);
  const [hideFullscreen, setHideFullscreen] = useState(true);
  const [hoverExpand, setHoverExpand] = useState(true);
  const [floatingPill, setFloatingPill] = useState(false);
  const [collapseDelay, setCollapseDelay] =
    useState<(typeof COLLAPSE_DELAYS)[number]["value"]>("2s");
  const [todoEnabled, setTodoEnabled] = useState(true);
  const [todoBadge, setTodoBadge] = useState(false);

  const notchInstalled = moduleStatus.notchInstalled;
  const notchRunning = moduleStatus.notchRunning;
  const controlsLocked = !notchInstalled;

  return (
    <div className="space-y-6 pb-8">
      <div>
        <div className="flex items-center gap-2.5">
          <h1 className="text-[18px] font-semibold tracking-tight text-[var(--text-primary)]">
            Notch
          </h1>
          {!notchInstalled ? (
            <>
              <span className="rounded-full border border-[var(--border-banner-warn)] bg-[var(--bg-banner-warn)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-banner-warn)]">
                Not Installed
              </span>
              <span className="rounded-full border border-[var(--border-card)] bg-[var(--bg-badge)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-secondary)]">
                Coming Soon
              </span>
            </>
          ) : notchRunning ? (
            <span className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-0.5 text-[11px] font-medium text-emerald-500">
              <span
                aria-hidden="true"
                className="h-1.5 w-1.5 rounded-full bg-emerald-500"
              />
              Running
            </span>
          ) : (
            <span className="rounded-full border border-[var(--border-card)] bg-[var(--bg-badge)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-secondary)]">
              Stopped
            </span>
          )}
        </div>
        <p className="mt-0.5 text-[12.5px] text-[var(--text-secondary)]">
          Top-edge interactive capsule controls for the lyco-notch module.
        </p>
      </div>

      {/* Not Installed Banner */}
      {!notchInstalled && (
        <div
          role="status"
          className="flex items-start gap-2.5 rounded-[10px] border border-[var(--border-banner-warn)] bg-[var(--bg-banner-warn)] px-3.5 py-3 text-[12px] text-[var(--text-banner-warn)]"
        >
          <AlertCircle size={15} className="mt-0.5 shrink-0" aria-hidden="true" />
          <div>
            <span className="font-medium">lyco-notch.exe not installed.</span>{" "}
            Controls below are locked in preview mode until{" "}
            <code className="font-mono">lyco-notch.exe</code> is placed beside{" "}
            <code className="font-mono">lyco-settings.exe</code> or in{" "}
            <code className="font-mono">C:\Program Files\lyco-shell\</code>.
          </div>
        </div>
      )}

      {/* Enable Notch Runtime Card */}
      <SettingCard className={controlsLocked ? "opacity-60" : ""}>
        <div className="flex items-start justify-between gap-4 px-4 py-3.5">
          <div className="flex items-start gap-3">
            <Power
              size={16}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div className="min-w-0">
              <div
                id={enableNotchLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Enable Notch
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {!notchInstalled
                  ? "Install lyco-notch.exe to enable the top-edge interactive capsule."
                  : notchRunning
                    ? "lyco-notch is currently running on the primary display."
                    : launchingNotch
                      ? "Launching lyco-notch.exe via Explorer…"
                      : "Launch lyco-notch.exe to activate the top-edge notch capsule."}
              </p>
              {moduleStatus.notchPath && (
                <p
                  title={moduleStatus.notchPath}
                  className="mt-1 truncate font-mono text-[11px] text-[var(--text-muted)]"
                >
                  {moduleStatus.notchPath}
                </p>
              )}
            </div>
          </div>

          <div className="pt-0.5">
            <ToggleSwitch
              id="enable-notch-switch"
              labelledBy={enableNotchLabelId}
              checked={notchRunning}
              disabled={!notchInstalled || notchRunning || launchingNotch}
              onChange={(next) => {
                if (next && !notchRunning) {
                  onLaunchNotch();
                }
              }}
            />
          </div>
        </div>
      </SettingCard>

      {/* Section 1: Layout & Size */}
      <section
        id="notch-layout-size"
        aria-disabled={controlsLocked}
        className={[
          "scroll-mt-5 space-y-2.5",
          controlsLocked ? "opacity-60" : "",
        ].join(" ")}
      >
        <SectionTitle title="Layout & Size" />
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
                disabled={controlsLocked}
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
              disabled={controlsLocked}
              onChange={setMinimalNotch}
            />
          </div>
        </SettingCard>
      </section>

      {/* Section 2: Appearance */}
      <section
        id="notch-appearance"
        aria-disabled={controlsLocked}
        className={[
          "scroll-mt-5 space-y-2.5",
          controlsLocked ? "opacity-60" : "",
        ].join(" ")}
      >
        <SectionTitle title="Appearance" />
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
                disabled={controlsLocked}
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
              disabled={controlsLocked}
              onChange={setBorderRim}
            />
          </div>
        </SettingCard>
      </section>

      {/* Section 3: Floating & Behavior */}
      <section
        id="notch-floating-behavior"
        aria-disabled={controlsLocked}
        className={[
          "scroll-mt-5 space-y-2.5",
          controlsLocked ? "opacity-60" : "",
        ].join(" ")}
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
                players occupy the primary monitor.
              </p>
            </div>
            <ToggleSwitch
              id="notch-fullscreen-switch"
              labelledBy={hideFullscreenLabelId}
              checked={hideFullscreen}
              disabled={controlsLocked}
              onChange={setHideFullscreen}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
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
              disabled={controlsLocked}
              onChange={setHoverExpand}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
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
              disabled={controlsLocked}
              onChange={setFloatingPill}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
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
                disabled={controlsLocked}
                onChange={setCollapseDelay}
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Section 4: Todo List */}
      <section
        id="notch-todo-list"
        aria-disabled={controlsLocked}
        className={[
          "scroll-mt-5 space-y-2.5",
          controlsLocked ? "opacity-60" : "",
        ].join(" ")}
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
              disabled={controlsLocked}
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
              disabled={controlsLocked}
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
