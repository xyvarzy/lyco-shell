import { useId } from "react";
import {
  AppWindow,
  BatteryCharging,
  Check,
  Eye,
  Maximize2,
  MousePointerClick,
  PanelTop,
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
  LycoPalette,
  ModuleStatusPayload,
  NotchSurfaceStyle,
  SaveConfigInput,
  ShortcutAutoCloseMode,
  WhatsAppNotifPrivacy,
} from "../types";

const NOTCH_SURFACE_OPTIONS: readonly {
  value: NotchSurfaceStyle;
  label: string;
}[] = [
  { value: "pitch", label: "Pitch Black" },
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
];

const LYCO_PALETTE_OPTIONS: readonly {
  value: LycoPalette;
  label: string;
  hex?: string;
}[] = [
  { value: "default", label: "Default" },
  { value: "merah", label: "Merah", hex: "#EF4444" },
  { value: "kuning", label: "Kuning", hex: "#EAB308" },
  { value: "hijau", label: "Hijau", hex: "#10B981" },
  { value: "biru", label: "Biru", hex: "#3B82F6" },
  { value: "ungu", label: "Ungu", hex: "#8B5CF6" },
  { value: "pink", label: "Pink", hex: "#EC4899" },
  { value: "orange", label: "Orange", hex: "#F97316" },
];

const COLLAPSE_DELAYS = [
  { value: "0", label: "Instant" },
  { value: "1000", label: "1s" },
  { value: "2000", label: "2s" },
] as const;

const SHORTCUT_AUTO_CLOSE_OPTIONS: readonly {
  value: ShortcutAutoCloseMode;
  label: string;
}[] = [
  { value: "auto_close_5s", label: "Auto-close 5s" },
  { value: "esc_only", label: "Esc Only" },
];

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

const WHATSAPP_PRIVACY_OPTIONS: readonly {
  value: WhatsAppNotifPrivacy;
  label: string;
}[] = [
  { value: "count_only", label: "Notif Only" },
  { value: "sender_only", label: "Sender" },
  { value: "full", label: "Full" },
];

interface NotchPageProps {
  config: ConfigPayload;
  moduleStatus: ModuleStatusPayload;
  onUpdate: (patch: SaveConfigInput) => void;
}

export function NotchPage({
  config,
  moduleStatus,
  onUpdate,
}: NotchPageProps) {
  const enableNotchLabelId = useId();
  const floatingPillLabelId = useId();
  const autoHideMaxLabelId = useId();
  const autoHideFsLabelId = useId();
  const allowHoverFsLabelId = useId();
  const showBarFsLabelId = useId();
  const hoverExpandLabelId = useId();
  const batteryAlertsLabelId = useId();
  const rimLabelId = useId();

  const notch = config.notch;
  const notchEnabled = notch.enabled;
  const floatingPill = notch.floatingPill ?? false;
  const autoHideMaximized = notch.autoHideMaximized ?? true;
  const autoHideFullscreen = notch.autoHideFullscreen;
  const allowHoverOnFullscreen = notch.allowHoverOnFullscreen ?? false;
  const showBarOnFullscreen = allowHoverOnFullscreen
    ? (notch.showBarOnFullscreen ?? false)
    : false;
  const expandOnHover = notch.expandOnHover ?? true;
  const borderRim = notch.borderRim ?? true;
  const autoCollapseDelayMs = notch.autoCollapseDelayMs ?? 2000;
  const collapseDelay: (typeof COLLAPSE_DELAYS)[number]["value"] =
    autoCollapseDelayMs <= 0
      ? "0"
      : autoCollapseDelayMs <= 1500
        ? "1000"
        : "2000";
  const shortcutAutoCloseMode: ShortcutAutoCloseMode =
    notch.shortcutAutoCloseMode ?? "auto_close_5s";
  const whatsappNotifPrivacy: WhatsAppNotifPrivacy =
    notch.whatsappNotifPrivacy ?? "sender_only";
  const batteryAlertsEnabled = notch.batteryAlertsEnabled ?? true;
  const batteryDisplay: BatteryDisplayMode =
    notch.batteryDisplay ?? "icon_and_percent";
  const compactDateFormat: CompactDateFormat =
    notch.compactDateFormat ?? "day_month_short";
  const currentSurfaceStyle: NotchSurfaceStyle =
    notch.surfaceStyle === "pitch" ||
    notch.surfaceStyle === "dark" ||
    notch.surfaceStyle === "light"
      ? notch.surfaceStyle
      : "dark";
  const currentPalette: LycoPalette = notch.lycoPalet ?? "default";

  const showBarControlDisabled =
    !notchEnabled || !autoHideFullscreen || !allowHoverOnFullscreen;
  const notchActive = notchEnabled && moduleStatus.shellRunning;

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
          Top-edge DirectComposition interactive capsule inside{" "}
          <code className="font-mono">lyco-shell</code>. Changes apply live.
        </p>
      </div>

      {/* Section 1: Visibility & Fullscreen */}
      <section id="notch-visibility" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title="Visibility & Fullscreen" />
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
                  Display the top-center capsule with media controls, timers,
                  notes, clipboard, screen time, and Spotlight.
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

          <div
            className={[
              "flex items-center justify-between gap-4 px-4 py-3.5",
              !notchEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div>
              <div
                id={floatingPillLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Floating detached pill
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Detach the capsule slightly below the top bezel. Turn off for a
                flush top-edge silhouette.
              </p>
            </div>
            <ToggleSwitch
              id="notch-floating-pill-switch"
              labelledBy={floatingPillLabelId}
              checked={floatingPill}
              disabled={!notchEnabled}
              onChange={(next) => onUpdate({ notch: { floatingPill: next } })}
            />
          </div>

          <div
            className={[
              "flex items-start justify-between gap-4 px-4 py-3.5",
              !notchEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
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
                  Collapse the notch into a slim top-edge peek bar when a
                  standard application window is maximized (hover to reveal).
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

          <div
            className={[
              "flex items-start justify-between gap-4 px-4 py-3.5",
              !notchEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div className="flex items-start gap-3">
              <Maximize2
                size={15}
                className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
                aria-hidden="true"
              />
              <div className="min-w-0">
                <div
                  id={autoHideFsLabelId}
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
                labelledBy={autoHideFsLabelId}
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
              "flex items-start justify-between gap-4 px-4 py-3.5",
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
              "flex items-start justify-between gap-4 px-4 py-3.5 pl-9",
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
                  Render the subtle top handle during true fullscreen apps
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
      </section>

      {/* Section 2: Interaction */}
      <section
        id="notch-behavior"
        className={[
          "scroll-mt-5 space-y-2.5",
          !notchEnabled ? "opacity-50" : "",
        ].join(" ")}
      >
        <SectionTitle title="Interaction" />
        <SettingCard>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={hoverExpandLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Expand on hover
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Smoothly expand the notch when the cursor rests on the compact
                capsule. Turn off to open on click instead.
              </p>
            </div>
            <ToggleSwitch
              id="notch-hover-expand-switch"
              labelledBy={hoverExpandLabelId}
              checked={expandOnHover}
              disabled={!notchEnabled}
              onChange={(next) => onUpdate({ notch: { expandOnHover: next } })}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Auto-collapse delay
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Delay before returning to compact mode after the pointer leaves.
              </p>
            </div>
            <div className="w-[196px] shrink-0">
              <SegmentedControl
                ariaLabel="Auto-collapse delay"
                options={COLLAPSE_DELAYS}
                value={collapseDelay}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { autoCollapseDelayMs: Number(next) } })
                }
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Shortcut auto-close
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Behavior when the notch is opened using{" "}
                <kbd className="rounded border border-[var(--border-card)] bg-[var(--bg-kbd)] px-1 py-0.5 font-mono text-[10.5px] text-[var(--text-primary)]">
                  Ctrl+Alt+N
                </kbd>
                .
              </p>
            </div>
            <div className="w-[216px] shrink-0">
              <SegmentedControl
                ariaLabel="Shortcut auto-close"
                options={SHORTCUT_AUTO_CLOSE_OPTIONS}
                value={shortcutAutoCloseMode}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { shortcutAutoCloseMode: next } })
                }
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Section 3: Notifications */}
      <section
        id="notch-notifications"
        className={[
          "scroll-mt-5 space-y-2.5",
          !notchEnabled ? "opacity-50" : "",
        ].join(" ")}
      >
        <SectionTitle title="Notifications" />
        <SettingCard>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                WhatsApp toast privacy
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Choose how incoming WhatsApp notifications appear on the idle
                notch pill.
              </p>
            </div>
            <div className="w-[236px] shrink-0">
              <SegmentedControl
                ariaLabel="WhatsApp toast privacy"
                options={WHATSAPP_PRIVACY_OPTIONS}
                value={whatsappNotifPrivacy}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { whatsappNotifPrivacy: next } })
                }
              />
            </div>
          </div>

          <div className="flex items-start justify-between gap-4 px-4 py-3.5">
            <div className="flex items-start gap-3">
              <BatteryCharging
                size={15}
                className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
                aria-hidden="true"
              />
              <div>
                <div
                  id={batteryAlertsLabelId}
                  className="text-[13.5px] font-medium text-[var(--text-primary)]"
                >
                  Battery alerts
                </div>
                <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                  Show notch toasts for charging, unplugged, and system low
                  battery events.
                </p>
              </div>
            </div>
            <div className="pt-0.5">
              <ToggleSwitch
                id="notch-battery-alerts-switch"
                labelledBy={batteryAlertsLabelId}
                checked={batteryAlertsEnabled}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { batteryAlertsEnabled: next } })
                }
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Section 4: Display & Surface */}
      <section
        id="notch-display"
        className={[
          "scroll-mt-5 space-y-2.5",
          !notchEnabled ? "opacity-50" : "",
        ].join(" ")}
      >
        <SectionTitle title="Display & Surface" />
        <SettingCard>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Notch theme
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Surface style applied independently to the Notch and Spotlight,
                separate from Settings and Dock themes.
              </p>
            </div>
            <div className="w-[248px] shrink-0">
              <SegmentedControl
                ariaLabel="Notch theme"
                options={NOTCH_SURFACE_OPTIONS}
                value={currentSurfaceStyle}
                disabled={!notchEnabled}
                onChange={(next) => onUpdate({ notch: { surfaceStyle: next } })}
              />
            </div>
          </div>

          <div className="p-4">
            <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
              Lyco Palette
            </div>
            <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
              Ambient aura color for expanded Notch tabs and Spotlight. Ask
              Gemini, Translate, and notification toasts keep their dedicated
              semantic colors.
            </p>
            <div
              role="radiogroup"
              aria-label="Lyco Palette"
              className="mt-3 flex flex-wrap items-center gap-2.5"
            >
              {LYCO_PALETTE_OPTIONS.map((opt) => {
                const active = currentPalette === opt.value;
                if (opt.value === "default") {
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      disabled={!notchEnabled}
                      onClick={() =>
                        onUpdate({ notch: { lycoPalet: opt.value } })
                      }
                      className={[
                        "inline-flex cursor-pointer items-center gap-2 rounded-full border px-3 py-1.5 text-[12px] font-medium transition-all disabled:cursor-not-allowed",
                        active
                          ? "border-[var(--text-primary)] bg-[var(--bg-card-hover)] text-[var(--text-primary)] ring-2 ring-[var(--text-primary)]/20"
                          : "border-[var(--border-subtle)] bg-[var(--bg-card-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]",
                      ].join(" ")}
                    >
                      <span
                        aria-hidden="true"
                        className="h-3.5 w-3.5 rounded-full"
                        style={{
                          background:
                            "conic-gradient(#10B981, #3B82F6, #8B5CF6, #EC4899, #F59E0B, #10B981)",
                        }}
                      />
                      Default
                    </button>
                  );
                }
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-label={opt.label}
                    title={opt.label}
                    aria-checked={active}
                    disabled={!notchEnabled}
                    onClick={() =>
                      onUpdate({ notch: { lycoPalet: opt.value } })
                    }
                    className={[
                      "flex h-7 w-7 cursor-pointer items-center justify-center rounded-full border transition-transform hover:scale-105 disabled:cursor-not-allowed",
                      active
                        ? "scale-105 border-[var(--text-primary)] ring-2 ring-[var(--text-primary)]/35"
                        : "border-white/15",
                    ].join(" ")}
                    style={{ backgroundColor: opt.hex }}
                  >
                    {active ? (
                      <Check
                        aria-hidden="true"
                        className="h-3.5 w-3.5 text-white drop-shadow"
                      />
                    ) : null}
                  </button>
                );
              })}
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
              disabled={!notchEnabled}
              onChange={(next) => onUpdate({ notch: { borderRim: next } })}
            />
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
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
                onChange={(next) =>
                  onUpdate({ notch: { batteryDisplay: next } })
                }
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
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
                onChange={(next) =>
                  onUpdate({ notch: { compactDateFormat: next } })
                }
              />
            </div>
          </div>
        </SettingCard>
      </section>
    </div>
  );
}
