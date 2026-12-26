import { useEffect, useId, useState } from "react";
import {
  Check,
  ExternalLink,
  Eye,
  EyeOff,
  FolderOpen,
  RefreshCw,
  RotateCcw,
  X,
} from "lucide-react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type { LocalizedStrings } from "../i18n";
import type {
  AppLanguage,
  ConfigPayload,
  ModuleStatusPayload,
  NotchSurfaceStyle,
  SaveConfigInput,
} from "../types";

const LANGUAGE_OPTIONS: readonly { value: AppLanguage; label: string }[] = [
  { value: "en", label: "English" },
  { value: "id", label: "Bahasa Indonesia" },
];

const HOTKEY_SPECS: readonly {
  scopeKey: "global" | "expanded" | "shell";
  keys: readonly string[];
}[] = [
  { scopeKey: "global", keys: ["Alt", "Space"] },
  { scopeKey: "global", keys: ["Ctrl", "Alt", "Space"] },
  { scopeKey: "global", keys: ["Ctrl", "Alt", "N"] },
  { scopeKey: "expanded", keys: ["Ctrl", "Alt", "← / →"] },
  { scopeKey: "shell", keys: ["Ctrl", "Shift", "Alt", "Space"] },
  { scopeKey: "shell", keys: ["Ctrl", "Shift", "Alt", "O"] },
  { scopeKey: "shell", keys: ["Ctrl", "Shift", "Alt", "S"] },
  { scopeKey: "shell", keys: ["Ctrl", "Shift", "Alt", "D"] },
  { scopeKey: "shell", keys: ["Ctrl", "Shift", "Alt", "T"] },
  { scopeKey: "shell", keys: ["Ctrl", "Shift", "Alt", "Q"] },
];

interface GeneralPageProps {
  config: ConfigPayload;
  savedShellEnabled: boolean;
  pendingReloadShell: boolean;
  moduleStatus: ModuleStatusPayload;
  shellTransition: "starting" | "stopping" | null;
  autostartEnabled: boolean;
  autostartBusy: boolean;
  saving: boolean;
  language: AppLanguage;
  strings: LocalizedStrings;
  onChangeTheme: (style: NotchSurfaceStyle) => void;
  onChangeLanguage: (lang: AppLanguage) => void;
  onToggleAutostart: (next: boolean) => void;
  onToggleShell: (next: boolean) => void;
  onTogglePendingReloadShell: () => void;
  onReload: () => void;
  onOpenConfigFolder: () => void;
  onOpenExternalUrl: (url: string) => void;
  onResetToDefaults: () => void;
  onUpdate: (patch: SaveConfigInput) => void;
}

const GEMINI_API_KEY_URL = "https://aistudio.google.com/apikey";
const README_GEMINI_GUIDE_URL =
  "https://github.com/xyvarzy/lyco-shell/blob/main/README.md#gemini-api-key";
const README_CALENDAR_GUIDE_URL =
  "https://github.com/xyvarzy/lyco-shell/blob/main/README.md#google-calendar-ics";

function stripQuotes(raw: string): string {
  const trimmed = raw.trim();
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith('"') && trimmed.endsWith('"')) ||
      (trimmed.startsWith("'") && trimmed.endsWith("'")))
  ) {
    return trimmed.slice(1, -1).trim();
  }
  return trimmed;
}

function isValidIcsUrl(raw: string): boolean {
  const cleaned = stripQuotes(raw);
  if (!cleaned) return true;
  const lower = cleaned.toLowerCase();
  if (
    lower.startsWith("https://") ||
    lower.startsWith("http://") ||
    lower.startsWith("webcal://")
  ) {
    return lower.includes(".ics");
  }
  // Also allow local `.ics` file paths (e.g. `C:\path\to\calendar.ics` or `file:///...ics`).
  return lower.endsWith(".ics");
}

export function GeneralPage({
  config,
  savedShellEnabled,
  pendingReloadShell,
  moduleStatus,
  shellTransition,
  autostartEnabled,
  autostartBusy,
  saving,
  language,
  strings,
  onChangeTheme,
  onChangeLanguage,
  onToggleAutostart,
  onToggleShell,
  onTogglePendingReloadShell,
  onReload,
  onOpenConfigFolder,
  onOpenExternalUrl,
  onResetToDefaults,
  onUpdate,
}: GeneralPageProps) {
  const t = strings;
  const g = t.general;
  const sec = t.nav.general.sections;

  const enableShellLabelId = useId();
  const autostartLabelId = useId();
  const geminiInputId = useId();
  const calendarInputId = useId();
  const [confirmReset, setConfirmReset] = useState(false);

  const savedGeminiKey = config.notch.geminiApiKey ?? "";
  const savedCalendarUrl = config.notch.calendarIcsUrl ?? "";

  const [geminiDraft, setGeminiDraft] = useState(savedGeminiKey);
  const [calendarDraft, setCalendarDraft] = useState(savedCalendarUrl);
  const [showGeminiKey, setShowGeminiKey] = useState(false);
  const [showCalendarUrl, setShowCalendarUrl] = useState(false);

  useEffect(() => {
    setGeminiDraft(savedGeminiKey);
  }, [savedGeminiKey]);

  useEffect(() => {
    setCalendarDraft(savedCalendarUrl);
  }, [savedCalendarUrl]);

  const geminiDirty = geminiDraft.trim() !== savedGeminiKey.trim();
  const calendarDirty = calendarDraft.trim() !== savedCalendarUrl.trim();
  const calendarValid = isValidIcsUrl(calendarDraft);
  const geminiConfigured = savedGeminiKey.trim().length > 0;
  const calendarConfigured = savedCalendarUrl.trim().length > 0;

  const commitGeminiKey = (nextRaw: string) => {
    const trimmed = nextRaw.trim();
    if (trimmed === savedGeminiKey.trim()) return;
    onUpdate({ notch: { geminiApiKey: trimmed } });
  };

  const commitCalendarUrl = (nextRaw: string) => {
    const cleaned = stripQuotes(nextRaw);
    if (!isValidIcsUrl(cleaned)) return;
    if (cleaned === savedCalendarUrl.trim()) return;
    onUpdate({ notch: { calendarIcsUrl: cleaned } });
  };

  const shellInstalled = moduleStatus.shellInstalled;
  const shellRunning = moduleStatus.shellRunning;
  const shellChecked =
    shellTransition === "starting"
      ? true
      : shellTransition === "stopping"
        ? false
        : config.shellEnabled;

  const currentTheme: NotchSurfaceStyle =
    config.settingsTheme === "pitch" ||
    config.settingsTheme === "dark" ||
    config.settingsTheme === "light"
      ? config.settingsTheme
      : "light";

  const themeOptions: readonly { value: NotchSurfaceStyle; label: string }[] = [
    { value: "pitch", label: t.themes.pitch },
    { value: "dark", label: t.themes.dark },
    { value: "light", label: t.themes.light },
  ];

  const handleConfirmReset = () => {
    setConfirmReset(false);
    onResetToDefaults();
  };

  return (
    <div className="space-y-8 pb-8">
      <div>
        <h1 className="text-[19px] font-semibold tracking-tight text-[var(--text-primary)]">
          {g.title}
        </h1>
        <p className="mt-1 text-[12.5px] text-[var(--text-secondary)]">
          {g.subtitle}
          {!shellInstalled && (
            <span className="ml-2 text-[var(--text-banner-warn)]">
              · {t.status.notInstalled}
            </span>
          )}
          {shellInstalled && !shellRunning && (
            <span className="ml-2 text-[var(--text-muted)]">
              · {t.status.stopped}
            </span>
          )}
        </p>
      </div>

      {/* Section 1: Runtime & Startup */}
      <section id="general-runtime" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title={sec["general-runtime"]} />

        {!shellInstalled && (
          <div
            role="status"
            className="border-l-2 border-[var(--border-banner-warn)] py-1 pl-3 text-[12px] text-[var(--text-banner-warn)]"
          >
            <span className="font-medium">{g.notDetectedTitle}</span>{" "}
            {g.notDetectedBody}
          </div>
        )}

        <SettingCard className={!shellInstalled ? "opacity-60" : ""}>
          <div className="flex items-start justify-between gap-6 py-3.5">
            <div className="min-w-0">
              <div
                id={enableShellLabelId}
                title={moduleStatus.shellPath ?? undefined}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {g.enableShell}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {!shellInstalled
                  ? g.enableShellMissing
                  : shellTransition === "stopping"
                    ? g.enableShellStopping
                    : shellTransition === "starting"
                      ? g.enableShellStarting
                      : g.enableShellDesc}
              </p>
            </div>

            <div className="pt-0.5">
              <ToggleSwitch
                id="enable-shell-switch"
                labelledBy={enableShellLabelId}
                checked={shellChecked}
                disabled={!shellInstalled || shellTransition !== null}
                onChange={onToggleShell}
              />
            </div>
          </div>

          <div
            className={[
              "flex items-center justify-between gap-6 py-3.5",
              !shellInstalled || !savedShellEnabled ? "opacity-50" : "",
            ].join(" ")}
          >
            <div className="min-w-0">
              <div className="flex items-baseline gap-2">
                <span className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  {g.reloadShell}
                </span>
                {pendingReloadShell && (
                  <span className="text-[11px] font-medium text-emerald-500">
                    {g.reloadPending}
                  </span>
                )}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {g.reloadShellDesc}
              </p>
            </div>

            <button
              type="button"
              disabled={!shellInstalled || !savedShellEnabled || saving}
              aria-pressed={pendingReloadShell}
              onClick={onTogglePendingReloadShell}
              className={[
                "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md px-3 text-[12px] font-medium transition-colors duration-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                !shellInstalled || !savedShellEnabled || saving
                  ? "cursor-not-allowed bg-[var(--bg-control-disabled)] text-[var(--text-muted)]"
                  : pendingReloadShell
                    ? "cursor-pointer bg-emerald-500/15 text-emerald-500 hover:bg-emerald-500/25"
                    : "cursor-pointer bg-[var(--bg-control)] text-[var(--text-primary)] hover:bg-[var(--bg-control-hover)]",
              ].join(" ")}
            >
              <RefreshCw size={12.5} aria-hidden="true" />
              <span>{g.reload}</span>
            </button>
          </div>

          <div className="flex items-start justify-between gap-6 py-3.5">
            <div className="min-w-0">
              <div
                id={autostartLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {g.startWithWindows}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {g.startWithWindowsDesc}
              </p>
            </div>

            <div className="pt-0.5">
              <ToggleSwitch
                id="autostart-switch"
                labelledBy={autostartLabelId}
                checked={autostartEnabled}
                disabled={(!shellInstalled && !autostartEnabled) || autostartBusy}
                onChange={onToggleAutostart}
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Section 2: Appearance (Language + Settings Theme) */}
      <section id="general-appearance" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title={sec["general-appearance"]} />
        <SettingCard>
          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {g.language}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {g.languageDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={g.language}
                options={LANGUAGE_OPTIONS}
                value={language}
                onChange={onChangeLanguage}
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {g.theme}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {g.themeDesc}
              </p>
            </div>
            <div className="shrink-0">
              <SegmentedControl
                ariaLabel={g.themeAria}
                options={themeOptions}
                value={currentTheme}
                onChange={onChangeTheme}
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Section 3: Integrations */}
      <section id="general-integrations" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title={sec["general-integrations"]} />

        <p className="border-l-2 border-[var(--border-strong)] py-0.5 pl-3 text-[12px] leading-relaxed text-[var(--text-secondary)]">
          <span className="font-medium text-[var(--text-primary)]">
            {g.privacyTitle}
          </span>{" "}
          — {g.privacyBody}
        </p>

        <SettingCard>
          <div className="space-y-2.5 py-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-baseline gap-2">
                <label
                  htmlFor={geminiInputId}
                  className="text-[13.5px] font-medium text-[var(--text-primary)]"
                >
                  {g.geminiTitle}
                </label>
                <span className="text-[11px] text-[var(--text-muted)]">
                  {geminiConfigured
                    ? t.status.configured
                    : t.status.notConfigured}
                </span>
              </div>

              <button
                type="button"
                onClick={() => onOpenExternalUrl(GEMINI_API_KEY_URL)}
                className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md bg-[var(--bg-control)] px-2.5 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:bg-[var(--bg-control-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <span>{g.geminiGetKey}</span>
                <ExternalLink size={11} aria-hidden="true" />
              </button>
            </div>

            <div className="flex items-center gap-2">
              <div className="relative flex-1">
                <input
                  id={geminiInputId}
                  type={showGeminiKey ? "text" : "password"}
                  value={geminiDraft}
                  onChange={(e) => setGeminiDraft(e.target.value)}
                  onBlur={() => commitGeminiKey(geminiDraft)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      commitGeminiKey(geminiDraft);
                    }
                  }}
                  placeholder="AIzaSy..."
                  autoComplete="off"
                  spellCheck={false}
                  className="h-9 w-full select-text rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-input)] pr-9 pl-3 font-mono text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--border-strong)] focus:outline-none"
                />
                <button
                  type="button"
                  aria-label={showGeminiKey ? g.hideApiKey : g.showApiKey}
                  title={showGeminiKey ? g.hide : g.show}
                  onClick={() => setShowGeminiKey((v) => !v)}
                  className="absolute top-1/2 right-2 flex h-6 w-6 -translate-y-1/2 cursor-pointer items-center justify-center rounded text-[var(--text-muted)] transition-colors hover:text-[var(--text-primary)]"
                >
                  {showGeminiKey ? <EyeOff size={13.5} /> : <Eye size={13.5} />}
                </button>
              </div>

              {geminiDirty && (
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => commitGeminiKey(geminiDraft)}
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-emerald-500/15 px-3 text-[12px] font-medium text-emerald-500 transition-colors hover:bg-emerald-500/25"
                >
                  <Check size={13} aria-hidden="true" />
                  <span>{g.save}</span>
                </button>
              )}

              {(geminiConfigured || geminiDraft.length > 0) && (
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => {
                    setGeminiDraft("");
                    commitGeminiKey("");
                  }}
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-control-hover)] hover:text-[var(--text-primary)]"
                >
                  <X size={12.5} aria-hidden="true" />
                  <span>{g.clear}</span>
                </button>
              )}
            </div>

            <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
              {g.geminiHelp}{" "}
              <span>{g.readmeGuidePrefix}</span>{" "}
              <button
                type="button"
                onClick={() => onOpenExternalUrl(README_GEMINI_GUIDE_URL)}
                className="inline cursor-pointer font-medium text-[var(--text-primary)] underline decoration-[var(--border-strong)] underline-offset-2 transition-opacity hover:opacity-80"
              >
                {g.readmeGuideLink}
              </button>
            </p>
          </div>

          <div className="space-y-2.5 py-3.5">
            <div className="flex items-baseline gap-2">
              <label
                htmlFor={calendarInputId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {g.calendarTitle}
              </label>
              <span className="text-[11px] text-[var(--text-muted)]">
                {calendarConfigured
                  ? t.status.configured
                  : t.status.notConfigured}
              </span>
            </div>

            <div className="flex items-center gap-2">
              <div className="relative flex-1">
                <input
                  id={calendarInputId}
                  type={showCalendarUrl ? "text" : "password"}
                  value={calendarDraft}
                  onChange={(e) => setCalendarDraft(e.target.value)}
                  onBlur={() => commitCalendarUrl(calendarDraft)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      commitCalendarUrl(calendarDraft);
                    }
                  }}
                  placeholder="https://calendar.google.com/calendar/ical/.../basic.ics"
                  autoComplete="off"
                  spellCheck={false}
                  aria-invalid={!calendarValid}
                  className={[
                    "h-9 w-full select-text rounded-lg border bg-[var(--bg-input)] pr-9 pl-3 font-mono text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none",
                    !calendarValid
                      ? "border-red-500/60 focus:border-red-500"
                      : "border-[var(--border-subtle)] focus:border-[var(--border-strong)]",
                  ].join(" ")}
                />
                <button
                  type="button"
                  aria-label={
                    showCalendarUrl ? g.hideCalendarUrl : g.showCalendarUrl
                  }
                  title={showCalendarUrl ? g.hide : g.show}
                  onClick={() => setShowCalendarUrl((v) => !v)}
                  className="absolute top-1/2 right-2 flex h-6 w-6 -translate-y-1/2 cursor-pointer items-center justify-center rounded text-[var(--text-muted)] transition-colors hover:text-[var(--text-primary)]"
                >
                  {showCalendarUrl ? (
                    <EyeOff size={13.5} />
                  ) : (
                    <Eye size={13.5} />
                  )}
                </button>
              </div>

              {calendarDirty && calendarValid && (
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => commitCalendarUrl(calendarDraft)}
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-emerald-500/15 px-3 text-[12px] font-medium text-emerald-500 transition-colors hover:bg-emerald-500/25"
                >
                  <Check size={13} aria-hidden="true" />
                  <span>{g.save}</span>
                </button>
              )}

              {(calendarConfigured || calendarDraft.length > 0) && (
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => {
                    setCalendarDraft("");
                    commitCalendarUrl("");
                  }}
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-control-hover)] hover:text-[var(--text-primary)]"
                >
                  <X size={12.5} aria-hidden="true" />
                  <span>{g.clear}</span>
                </button>
              )}
            </div>

            {!calendarValid && (
              <p className="text-[11.5px] text-red-400">{g.calendarInvalid}</p>
            )}

            <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
              {g.calendarHelp}{" "}
              <span>{g.readmeGuidePrefix}</span>{" "}
              <button
                type="button"
                onClick={() => onOpenExternalUrl(README_CALENDAR_GUIDE_URL)}
                className="inline cursor-pointer font-medium text-[var(--text-primary)] underline decoration-[var(--border-strong)] underline-offset-2 transition-opacity hover:opacity-80"
              >
                {g.readmeGuideLink}
              </button>
            </p>
          </div>
        </SettingCard>
      </section>

      {/* Section 4: Hotkeys */}
      <section id="general-hotkeys" className="scroll-mt-5 space-y-2.5">
        <div className="space-y-0.5">
          <SectionTitle title={sec["general-hotkeys"]} />
          <p className="text-[12px] text-[var(--text-muted)]">
            {g.hotkeysIntro}
          </p>
        </div>
        <SettingCard>
          {HOTKEY_SPECS.map((item, index) => (
            <div
              key={item.keys.join("+")}
              className="flex items-center justify-between gap-4 py-2.5"
            >
              <div className="min-w-0">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  {g.hotkeyActions[index] ?? ""}
                </div>
                <div className="text-[11px] text-[var(--text-muted)]">
                  {g.hotkeyScopes[item.scopeKey]}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1">
                {item.keys.map((keyCap, idx) => (
                  <span key={keyCap} className="inline-flex items-center gap-1">
                    {idx > 0 && (
                      <span className="text-[10px] text-[var(--text-muted)]">
                        +
                      </span>
                    )}
                    <kbd className="rounded bg-[var(--bg-kbd)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--text-secondary)]">
                      {keyCap}
                    </kbd>
                  </span>
                ))}
              </div>
            </div>
          ))}
        </SettingCard>
      </section>

      {/* Section 5: Config & System */}
      <section id="general-system" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title={sec["general-system"]} />
        <SettingCard>
          <div className="flex flex-wrap items-center justify-between gap-3 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="flex items-baseline gap-2">
                <span
                  title={config.configPath}
                  className="text-[13.5px] font-medium text-[var(--text-primary)]"
                >
                  {g.activeConfig}
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">
                  {config.fileExists ? t.status.loaded : t.status.defaults}
                </span>
              </div>
              <p
                title={config.configPath}
                className="mt-0.5 truncate font-mono text-[11px] text-[var(--text-muted)]"
              >
                {config.configPath}
              </p>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                onClick={onOpenConfigFolder}
                className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:bg-[var(--bg-control-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <FolderOpen size={12.5} aria-hidden="true" />
                <span>{g.openConfigFolder}</span>
              </button>
              <button
                type="button"
                aria-label={g.reloadAria}
                onClick={onReload}
                className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:bg-[var(--bg-control-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <RefreshCw size={12.5} aria-hidden="true" />
                <span>{g.reload}</span>
              </button>
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {g.pinSync}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {g.pinSyncDesc(
                  config.pinnedAppsCount,
                  config.hiddenTaskbarPinsCount,
                )}
              </p>
            </div>
            <button
              type="button"
              disabled={config.hiddenTaskbarPinsCount === 0}
              onClick={() => onUpdate({ clearHiddenTaskbarPins: true })}
              className={[
                "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md px-2.5 text-[12px] font-medium transition-colors duration-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                config.hiddenTaskbarPinsCount > 0
                  ? "cursor-pointer bg-[var(--bg-control)] text-[var(--text-primary)] hover:bg-[var(--bg-control-hover)]"
                  : "cursor-not-allowed bg-[var(--bg-control-disabled)] text-[var(--text-muted)]",
              ].join(" ")}
            >
              <RotateCcw size={12} aria-hidden="true" />
              <span>{g.restorePins}</span>
            </button>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-4 py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {g.resetDefaults}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {g.resetDefaultsDesc}
              </p>
            </div>

            {confirmReset ? (
              <div className="flex shrink-0 items-center gap-2">
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => setConfirmReset(false)}
                  className="inline-flex h-8 cursor-pointer items-center rounded-md bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-control-hover)] hover:text-[var(--text-primary)]"
                >
                  {t.app.cancel}
                </button>
                <button
                  type="button"
                  disabled={saving}
                  onClick={handleConfirmReset}
                  className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md bg-red-500/15 px-3 text-[12px] font-medium text-red-400 transition-colors hover:bg-red-500/25"
                >
                  <RotateCcw size={12} aria-hidden="true" />
                  <span>{g.confirmReset}</span>
                </button>
              </div>
            ) : (
              <button
                type="button"
                disabled={saving}
                onClick={() => setConfirmReset(true)}
                className="inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors duration-100 hover:bg-red-500/12 hover:text-red-400 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <RotateCcw size={12} aria-hidden="true" />
                <span>{g.resetDefaults}</span>
              </button>
            )}
          </div>
        </SettingCard>
      </section>
    </div>
  );
}
