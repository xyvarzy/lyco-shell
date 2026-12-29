import { useEffect, useId, useState } from "react";
import { Ban, Check, RefreshCw } from "lucide-react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type { LocalizedStrings } from "../i18n";
import type {
  BatteryDisplayMode,
  CompactDateFormat,
  ConfigPayload,
  LycoduckMode,
  NotchMonitorMode,
  LycoPalette,
  ModuleStatusPayload,
  NotchLanguage,
  NotchSurfaceStyle,
  SaveConfigInput,
  ShortcutAutoCloseMode,
  WhatsAppNotifPrivacy,
} from "../types";

const LYCO_PALETTE_HEX: Record<LycoPalette, string | undefined> = {
  default: undefined,
  disable: undefined,
  merah: "#EF4444",
  kuning: "#EAB308",
  hijau: "#10B981",
  biru: "#3B82F6",
  ungu: "#8B5CF6",
  pink: "#EC4899",
  orange: "#F97316",
};

const PALETTE_KEYS: readonly LycoPalette[] = [
  "default",
  "disable",
  "merah",
  "kuning",
  "hijau",
  "biru",
  "ungu",
  "pink",
  "orange",
];

interface NotchPageProps {
  config: ConfigPayload;
  savedNotchEnabled: boolean;
  pendingReloadNotch: boolean;
  moduleStatus: ModuleStatusPayload;
  strings: LocalizedStrings;
  onTogglePendingReloadNotch: () => void;
  onUpdate: (patch: SaveConfigInput) => void;
}

export function NotchPage({
  config,
  savedNotchEnabled,
  pendingReloadNotch,
  moduleStatus,
  strings,
  onTogglePendingReloadNotch,
  onUpdate,
}: NotchPageProps) {
  const t = strings;
  const n = t.notch;
  const sec = t.nav.notch.sections;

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
  const collapseDelay: "0" | "1000" | "2000" =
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
  const currentLycoduckMode: LycoduckMode = notch.lycoduckMode ?? "auto";
  const currentMonitorMode: NotchMonitorMode =
    notch.monitorMode === "all_monitors" ? "all_monitors" : "primary_follow_hover";
  const monitorModeOptions: readonly { value: NotchMonitorMode; label: string }[] = [
    { value: "primary_follow_hover", label: n.monitorModePrimaryFollowHover },
    { value: "all_monitors", label: n.monitorModeAll },
  ];
  const homeAnimationEnabled = notch.homeAnimationEnabled ?? true;
  const homeAnimationLabelId = useId();
  const currentNotchLanguage: NotchLanguage =
    notch.notchLanguage === "id" ? "id" : "en";
  const savedNickname = (notch.homeNickname ?? "").slice(0, 10);
  const [nicknameDraft, setNicknameDraft] = useState(savedNickname);
  useEffect(() => {
    setNicknameDraft(savedNickname);
  }, [savedNickname]);
  const notchLanguageOptions: readonly { value: NotchLanguage; label: string }[] = [
    { value: "en", label: n.notchLangEn },
    { value: "id", label: n.notchLangId },
  ];
  const lycoduckModeOptions: readonly { value: LycoduckMode; label: string }[] = [
    { value: "auto", label: n.lycoduckAuto },
    { value: "wake_up", label: n.lycoduckWakeUp },
    { value: "productive", label: n.lycoduckProductive },
    { value: "sleep", label: n.lycoduckSleep },
  ];

  const showBarControlDisabled =
    !notchEnabled || !autoHideFullscreen || !allowHoverOnFullscreen;
  const notchActive = notchEnabled && moduleStatus.shellRunning;

  const collapseDelays: readonly { value: "0" | "1000" | "2000"; label: string }[] = [
    { value: "0", label: n.instant },
    { value: "1000", label: "1s" },
    { value: "2000", label: "2s" },
  ];

  const shortcutCloseOptions: readonly {
    value: ShortcutAutoCloseMode;
    label: string;
  }[] = [
    { value: "auto_close_5s", label: n.autoClose5s },
    { value: "esc_only", label: n.escOnly },
  ];

  const waPrivacyOptions: readonly {
    value: WhatsAppNotifPrivacy;
    label: string;
  }[] = [
    { value: "count_only", label: n.waCountOnly },
    { value: "sender_only", label: n.waSenderOnly },
    { value: "full", label: n.waFull },
  ];

  const notchThemeOptions: readonly {
    value: NotchSurfaceStyle;
    label: string;
  }[] = [
    { value: "pitch", label: t.themes.pitch },
    { value: "dark", label: t.themes.dark },
    { value: "light", label: t.themes.light },
  ];

  const batteryDisplayOptions: readonly {
    value: BatteryDisplayMode;
    label: string;
  }[] = [
    { value: "icon", label: n.batteryIcon },
    { value: "percent", label: n.batteryPercent },
    { value: "icon_and_percent", label: n.batteryBoth },
    { value: "none", label: n.batteryNone },
  ];

  const compactDateOptions: readonly {
    value: CompactDateFormat;
    label: string;
  }[] = [
    { value: "day_month_short", label: "01 Jan" },
    { value: "day_month_numeric", label: "01/01" },
    { value: "none", label: n.idleDateNone },
  ];

  return (
    <div className="space-y-8 pb-8">
      <div>
        <h1 className="text-[19px] font-semibold tracking-tight text-[var(--text-primary)]">
          {n.title}
        </h1>
        <p className="mt-1 text-[12.5px] text-[var(--text-secondary)]">
          {n.subtitle}
          {!notchActive && (
            <span className="ml-2 text-[var(--text-muted)]">
              · {notchEnabled ? t.status.enabledStopped : t.status.disabled}
            </span>
          )}
        </p>
      </div>

      {/* Section 1: Visibility & Fullscreen */}
      <section id="notch-visibility" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title={sec["notch-visibility"]} />
        <SettingCard>
          <div className="flex items-start justify-between gap-6 py-3.5">
            <div className="min-w-0">
              <div
                id={enableNotchLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.enableNotch}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {n.enableNotchDesc}
              </p>
            </div>

            <div className="pt-0.5">
              <ToggleSwitch
                id="notch-enable-switch"
                labelledBy={enableNotchLabelId}
                checked={notchEnabled}
                onChange={(next) => onUpdate({ notch: { enabled: next } })}
              />
            </div>
          </div>

          <div
            className={[
              "flex items-center justify-between gap-6 py-3.5",
              !savedNotchEnabled || !moduleStatus.shellRunning
                ? "opacity-50"
                : "",
            ].join(" ")}
          >
            <div className="min-w-0">
              <div className="flex items-baseline gap-2">
                <span className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  {n.reloadNotch}
                </span>
                {pendingReloadNotch && (
                  <span className="text-[11px] font-medium text-emerald-500">
                    {n.reloadPending}
                  </span>
                )}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {n.reloadNotchDesc}
              </p>
            </div>

            <button
              type="button"
              disabled={!savedNotchEnabled || !moduleStatus.shellRunning}
              aria-pressed={pendingReloadNotch}
              onClick={onTogglePendingReloadNotch}
              className={[
                "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md px-3 text-[12px] font-medium transition-colors duration-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                !savedNotchEnabled || !moduleStatus.shellRunning
                  ? "cursor-not-allowed bg-[var(--bg-control-disabled)] text-[var(--text-muted)]"
                  : pendingReloadNotch
                    ? "cursor-pointer bg-emerald-500/15 text-emerald-500 hover:bg-emerald-500/25"
                    : "cursor-pointer bg-[var(--bg-control)] text-[var(--text-primary)] hover:bg-[var(--bg-control-hover)]",
              ].join(" ")}
            >
              <RefreshCw size={12.5} aria-hidden="true" />
              <span>{t.general.reload}</span>
            </button>
          </div>

          <div
            className={[
              "flex items-center justify-between gap-6 py-3.5",
              !notchEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div>
              <div
                id={floatingPillLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.floatingPill}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.floatingPillDesc}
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
              "flex items-center justify-between gap-6 py-3.5",
              !notchEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.monitorMode}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {currentMonitorMode === "all_monitors"
                  ? n.monitorModeAllDesc
                  : n.monitorModePrimaryFollowHoverDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.monitorModeAria}
                options={monitorModeOptions}
                value={currentMonitorMode}
                disabled={!notchEnabled}
                onChange={(next) => onUpdate({ notch: { monitorMode: next } })}
              />
            </div>
          </div>

          <div
            className={[
              "flex items-start justify-between gap-6 py-3.5",
              !notchEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div className="min-w-0">
              <div
                id={autoHideMaxLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.shrinkMaximized}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {n.shrinkMaximizedDesc}
              </p>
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
              "flex items-start justify-between gap-6 py-3.5",
              !notchEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div className="min-w-0">
              <div
                id={autoHideFsLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.autoHideFs}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {n.autoHideFsDesc}
              </p>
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
              "flex items-start justify-between gap-6 py-3.5",
              !notchEnabled || !autoHideFullscreen ? "opacity-50" : "",
            ].join(" ")}
          >
            <div className="min-w-0">
              <div
                id={allowHoverFsLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.allowHoverFs}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {n.allowHoverFsDesc}
              </p>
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
              "flex items-start justify-between gap-6 py-3.5 pl-4",
              showBarControlDisabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div className="min-w-0">
              <div
                id={showBarFsLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.showPeekBarFs}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {n.showPeekBarFsDesc}
              </p>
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
        <SectionTitle title={sec["notch-behavior"]} />
        <SettingCard>
          <div className="flex items-center justify-between gap-6 py-3.5">
            <div>
              <div
                id={hoverExpandLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.expandOnHover}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.expandOnHoverDesc}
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

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.autoCollapseDelay}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.autoCollapseDelayDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.autoCollapseAria}
                options={collapseDelays}
                value={collapseDelay}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { autoCollapseDelayMs: Number(next) } })
                }
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.shortcutAutoClose}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.shortcutAutoClosePrefix}{" "}
                <kbd className="rounded bg-[var(--bg-kbd)] px-1 py-0.5 font-mono text-[10.5px] text-[var(--text-secondary)]">
                  Ctrl+Alt+N
                </kbd>
                .
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.shortcutAutoCloseAria}
                options={shortcutCloseOptions}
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
        <SectionTitle title={sec["notch-notifications"]} />
        <SettingCard>
          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.waPrivacy}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.waPrivacyDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.waPrivacyAria}
                options={waPrivacyOptions}
                value={whatsappNotifPrivacy}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { whatsappNotifPrivacy: next } })
                }
              />
            </div>
          </div>

          <div className="flex items-start justify-between gap-6 py-3.5">
            <div>
              <div
                id={batteryAlertsLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.batteryAlerts}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.batteryAlertsDesc}
              </p>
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
        <SectionTitle title={sec["notch-display"]} />
        <SettingCard>
          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.notchTheme}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.notchThemeDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.notchThemeAria}
                options={notchThemeOptions}
                value={currentSurfaceStyle}
                disabled={!notchEnabled}
                onChange={(next) => onUpdate({ notch: { surfaceStyle: next } })}
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.notchLanguage}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.notchLanguageDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.notchLanguageAria}
                options={notchLanguageOptions}
                value={currentNotchLanguage}
                disabled={!notchEnabled}
                onChange={(next) => onUpdate({ notch: { notchLanguage: next } })}
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.homeNickname}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.homeNicknameDesc}
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <input
                type="text"
                aria-label={n.homeNickname}
                maxLength={10}
                placeholder={n.homeNicknamePlaceholder}
                disabled={!notchEnabled}
                value={nicknameDraft}
                onChange={(e) => {
                  const clamped = e.target.value.slice(0, 10);
                  setNicknameDraft(clamped);
                  onUpdate({ notch: { homeNickname: clamped } });
                }}
                className="w-[152px] rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-segment-track)] px-3 py-1.5 text-[12.5px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-tertiary)] focus:border-[var(--text-secondary)] disabled:cursor-not-allowed"
              />
              <span className="w-[30px] text-right text-[11px] tabular-nums text-[var(--text-tertiary)]">
                {nicknameDraft.length}/10
              </span>
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div
                id={homeAnimationLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.homeAnimationEnabled}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.homeAnimationEnabledDesc}
              </p>
            </div>
            <div className="shrink-0">
              <ToggleSwitch
                id="notch-home-animation-switch"
                labelledBy={homeAnimationLabelId}
                checked={homeAnimationEnabled}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { homeAnimationEnabled: next } })
                }
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.lycoduckMode}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.lycoduckModeDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.lycoduckModeAria}
                options={lycoduckModeOptions}
                value={currentLycoduckMode}
                disabled={!notchEnabled || !homeAnimationEnabled}
                onChange={(next) => onUpdate({ notch: { lycoduckMode: next } })}
              />
            </div>
          </div>

          <div className="py-3.5">
            <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
              {n.lycoPalette}
            </div>
            <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
              {n.lycoPaletteDesc}
            </p>
            <div
              role="radiogroup"
              aria-label={n.lycoPaletteAria}
              className="mt-3 flex flex-wrap items-center gap-2.5"
            >
              {PALETTE_KEYS.map((key) => {
                const label = t.paletteNames[key];
                const hex = LYCO_PALETTE_HEX[key];
                const active = currentPalette === key;
                if (key === "default" || key === "disable") {
                  return (
                    <button
                      key={key}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      disabled={!notchEnabled}
                      onClick={() => onUpdate({ notch: { lycoPalet: key } })}
                      className={[
                        "inline-flex cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-full px-3 py-1.5 text-[12px] font-medium transition-all disabled:cursor-not-allowed",
                        active
                          ? "bg-[var(--bg-segment-active)] text-[var(--segment-active-text)]"
                          : "bg-[var(--bg-segment-track)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]",
                      ].join(" ")}
                    >
                      {key === "default" ? (
                        <span
                          aria-hidden="true"
                          className="h-3.5 w-3.5 rounded-full"
                          style={{
                            background:
                              "conic-gradient(#10B981, #3B82F6, #8B5CF6, #EC4899, #F59E0B, #10B981)",
                          }}
                        />
                      ) : (
                        <Ban size={13} strokeWidth={2} aria-hidden="true" />
                      )}
                      {label}
                    </button>
                  );
                }
                return (
                  <button
                    key={key}
                    type="button"
                    role="radio"
                    aria-label={label}
                    title={label}
                    aria-checked={active}
                    disabled={!notchEnabled}
                    onClick={() => onUpdate({ notch: { lycoPalet: key } })}
                    className={[
                      "flex h-[26px] w-[26px] cursor-pointer items-center justify-center rounded-full transition-transform hover:scale-105 disabled:cursor-not-allowed",
                      active
                        ? "scale-105 ring-2 ring-[var(--text-primary)] ring-offset-2 ring-offset-[var(--bg-canvas)]"
                        : "opacity-85 hover:opacity-100",
                    ].join(" ")}
                    style={{ backgroundColor: hex }}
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

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div>
              <div
                id={rimLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {n.borderRim}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.borderRimDesc}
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

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.batteryDisplay}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.batteryDisplayDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.batteryDisplayAria}
                options={batteryDisplayOptions}
                value={batteryDisplay}
                disabled={!notchEnabled}
                onChange={(next) =>
                  onUpdate({ notch: { batteryDisplay: next } })
                }
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {n.idleDateFormat}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {n.idleDateFormatDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={n.idleDateFormatAria}
                options={compactDateOptions}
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
