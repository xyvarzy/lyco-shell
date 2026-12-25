import {
  AlertCircle,
  Calendar,
  Check,
  CheckCircle2,
  ExternalLink,
  Eye,
  EyeOff,
  FileCode2,
  FolderOpen,
  Keyboard,
  Power,
  RefreshCw,
  Rocket,
  RotateCcw,
  ShieldCheck,
  Sparkles,
  SunMoon,
  X,
} from "lucide-react";
import { useEffect, useId, useState } from "react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type {
  ConfigPayload,
  ModuleStatusPayload,
  NotchSurfaceStyle,
  SaveConfigInput,
} from "../types";

const GLOBAL_THEMES: readonly {
  value: NotchSurfaceStyle;
  label: string;
}[] = [
  { value: "pitch", label: "Pitch Black" },
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
];

const ACTIVE_HOTKEYS: readonly {
  action: string;
  scope: string;
  keys: readonly string[];
}[] = [
  {
    action: "Open Spotlight Launcher",
    scope: "Global",
    keys: ["Alt", "Space"],
  },
  {
    action: "Ask Gemini",
    scope: "Global",
    keys: ["Ctrl", "Alt", "Space"],
  },
  {
    action: "Toggle / Expand Notch",
    scope: "Global",
    keys: ["Ctrl", "Alt", "N"],
  },
  {
    action: "Switch Notch Pages",
    scope: "When expanded",
    keys: ["Ctrl", "Alt", "Left / Right"],
  },
  {
    action: "Toggle App Switcher",
    scope: "Shell",
    keys: ["Ctrl", "Shift", "Alt", "Space"],
  },
  {
    action: "Toggle Window Overview",
    scope: "Shell",
    keys: ["Ctrl", "Shift", "Alt", "O"],
  },
  {
    action: "Toggle Stage Manager",
    scope: "Shell",
    keys: ["Ctrl", "Shift", "Alt", "S"],
  },
  {
    action: "Cycle Dock Theme",
    scope: "Shell",
    keys: ["Ctrl", "Shift", "Alt", "D"],
  },
  {
    action: "Toggle Native Windows Taskbar",
    scope: "Shell",
    keys: ["Ctrl", "Shift", "Alt", "T"],
  },
  {
    action: "Emergency Graceful Exit",
    scope: "Shell",
    keys: ["Ctrl", "Shift", "Alt", "Q"],
  },
];

interface GeneralPageProps {
  config: ConfigPayload;
  moduleStatus: ModuleStatusPayload;
  shellTransition: "starting" | "stopping" | null;
  autostartEnabled: boolean;
  autostartBusy: boolean;
  saving: boolean;
  onChangeTheme: (style: NotchSurfaceStyle) => void;
  onToggleAutostart: (next: boolean) => void;
  onToggleShell: (next: boolean) => void;
  onReload: () => void;
  onOpenConfigFolder: () => void;
  onOpenExternalUrl: (url: string) => void;
  onResetToDefaults: () => void;
  onUpdate: (patch: SaveConfigInput) => void;
}

const GEMINI_API_KEY_URL = "https://aistudio.google.com/apikey";

function isValidIcsUrl(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return true;
  const lower = trimmed.toLowerCase();
  return (
    (lower.startsWith("https://") || lower.startsWith("http://")) &&
    lower.includes(".ics")
  );
}

export function GeneralPage({
  config,
  moduleStatus,
  shellTransition,
  autostartEnabled,
  autostartBusy,
  saving,
  onChangeTheme,
  onToggleAutostart,
  onToggleShell,
  onReload,
  onOpenConfigFolder,
  onOpenExternalUrl,
  onResetToDefaults,
  onUpdate,
}: GeneralPageProps) {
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
    const trimmed = nextRaw.trim();
    if (!isValidIcsUrl(trimmed)) return;
    if (trimmed === savedCalendarUrl.trim()) return;
    onUpdate({ notch: { calendarIcsUrl: trimmed } });
  };

  const shellInstalled = moduleStatus.shellInstalled;
  const shellRunning = moduleStatus.shellRunning;
  const shellChecked =
    shellTransition === "starting"
      ? true
      : shellTransition === "stopping"
        ? false
        : shellRunning;

  const currentTheme: NotchSurfaceStyle =
    config.settingsTheme === "pitch" ||
    config.settingsTheme === "dark" ||
    config.settingsTheme === "light"
      ? config.settingsTheme
      : "light";

  const handleConfirmReset = () => {
    setConfirmReset(false);
    onResetToDefaults();
  };

  return (
    <div className="space-y-6 pb-8">
      <div>
        <h1 className="text-[18px] font-semibold tracking-tight text-[var(--text-primary)]">
          General
        </h1>
        <p className="mt-0.5 text-[12.5px] text-[var(--text-secondary)]">
          Runtime lifecycle, global appearance, active hotkeys, and configuration
          utilities.
        </p>
      </div>

      {/* Section 1: Runtime & Startup */}
      <section id="general-runtime" className="scroll-mt-5 space-y-2.5">
        <div className="flex items-center justify-between gap-2">
          <SectionTitle title="Runtime & Startup" />
          {!shellInstalled ? (
            <span className="rounded-full border border-[var(--border-banner-warn)] bg-[var(--bg-banner-warn)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text-banner-warn)]">
              Not Installed
            </span>
          ) : shellRunning ? (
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

        {!shellInstalled && (
          <div
            role="status"
            className="flex items-start gap-2.5 rounded-[10px] border border-[var(--border-banner-warn)] bg-[var(--bg-banner-warn)] px-3.5 py-3 text-[12px] text-[var(--text-banner-warn)]"
          >
            <AlertCircle
              size={15}
              className="mt-0.5 shrink-0"
              aria-hidden="true"
            />
            <div>
              <span className="font-medium">lyco-shell.exe not detected.</span>{" "}
              Place <code className="font-mono">lyco-shell.exe</code> beside{" "}
              <code className="font-mono">lyco-settings.exe</code> or in{" "}
              <code className="font-mono">C:\Program Files\lyco-shell\</code>{" "}
              to enable runtime controls.
            </div>
          </div>
        )}

        <SettingCard className={!shellInstalled ? "opacity-60" : ""}>
          <div className="flex items-start justify-between gap-4 px-4 py-3.5">
            <div className="flex items-start gap-3">
              <Power
                size={16}
                className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
                aria-hidden="true"
              />
              <div className="min-w-0">
                <div
                  id={enableShellLabelId}
                  className="text-[13.5px] font-medium text-[var(--text-primary)]"
                >
                  Enable Shell
                </div>
                <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                  {!shellInstalled
                    ? "Install lyco-shell.exe first to launch the desktop shell runtime."
                    : shellTransition === "stopping"
                      ? "Signaling lyco-shell to exit gracefully, restore the Windows Taskbar, and stop Dock & Notch…"
                      : shellTransition === "starting"
                        ? "Saving shell_enabled and launching lyco-shell.exe…"
                        : "Master switch for the lyco-shell background process. Turning this off stops Dock & Notch and restores the native Windows Taskbar."}
                </p>
                {moduleStatus.shellPath && (
                  <p
                    title={moduleStatus.shellPath}
                    className="mt-1 truncate font-mono text-[11px] text-[var(--text-muted)]"
                  >
                    {moduleStatus.shellPath}
                  </p>
                )}
              </div>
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

          <div className="flex items-start justify-between gap-4 px-4 py-3.5">
            <div className="flex items-start gap-3">
              <Rocket
                size={15}
                className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
                aria-hidden="true"
              />
              <div className="min-w-0">
                <div
                  id={autostartLabelId}
                  className="text-[13.5px] font-medium text-[var(--text-primary)]"
                >
                  Start with Windows
                </div>
                <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                  Automatically launch <code className="font-mono">lyco-shell.exe</code>{" "}
                  when you sign in via{" "}
                  <code className="font-mono">HKCU\...\Run</code>.
                </p>
              </div>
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

      {/* Section 2: Appearance */}
      <section id="general-appearance" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title="Appearance" />
        <SettingCard>
          <div className="p-4">
            <div className="flex items-start gap-3">
              <SunMoon
                size={16}
                className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
                aria-hidden="true"
              />
              <div className="min-w-0 flex-1">
                <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  Theme
                </div>
                <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                  Applies only to lyco-settings. Notch and Dock keep their own
                  themes.
                </p>
                <div className="mt-3">
                  <SegmentedControl
                    ariaLabel="Settings Theme"
                    options={GLOBAL_THEMES}
                    value={currentTheme}
                    onChange={onChangeTheme}
                  />
                </div>
              </div>
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Section 3: Integrations (Google Gemini & Calendar) */}
      <section id="general-integrations" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title="Integrations" />

        {/* Transparent Privacy Banner */}
        <div className="flex items-start gap-2.5 rounded-[10px] border border-[var(--border-card)] bg-[var(--bg-card-subtle)] px-3.5 py-3 text-[12px] leading-relaxed text-[var(--text-secondary)]">
          <ShieldCheck
            size={15}
            className="mt-0.5 shrink-0 text-emerald-500"
            aria-hidden="true"
          />
          <p>
            <span className="font-medium text-[var(--text-primary)]">
              Private &amp; Local Only
            </span>{" "}
            — API key dan URL kalender disimpan secara lokal di perangkatmu (
            <code className="font-mono">config.toml</code>). Koneksi dikirim
            langsung dari PC-mu ke Google; developer tidak dapat melihat,
            mengakses, maupun mengumpulkan data atau API key milikmu.
          </p>
        </div>

        <SettingCard>
          {/* Google Gemini (Ask Gemini) */}
          <div className="space-y-2.5 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Sparkles
                  size={15}
                  className="shrink-0 text-[var(--text-secondary)]"
                  aria-hidden="true"
                />
                <label
                  htmlFor={geminiInputId}
                  className="text-[13.5px] font-medium text-[var(--text-primary)]"
                >
                  Google Gemini (Ask Gemini)
                </label>
                <span
                  className={[
                    "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10.5px] font-medium",
                    geminiConfigured
                      ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-500"
                      : "border-[var(--border-card)] bg-[var(--bg-badge)] text-[var(--text-secondary)]",
                  ].join(" ")}
                >
                  {geminiConfigured ? "Configured" : "Not configured"}
                </span>
              </div>

              <button
                type="button"
                onClick={() => onOpenExternalUrl(GEMINI_API_KEY_URL)}
                className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:border-[var(--border-strong)] hover:bg-[var(--bg-control-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <span>Get API Key</span>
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
                  className="h-9 w-full select-text rounded-lg border border-[var(--border-card)] bg-[var(--bg-segment-track)] pr-9 pl-3 font-mono text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--border-strong)] focus:outline-none"
                />
                <button
                  type="button"
                  aria-label={showGeminiKey ? "Hide API key" : "Show API key"}
                  title={showGeminiKey ? "Hide" : "Show"}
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
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg border border-emerald-500/40 bg-emerald-500/15 px-3 text-[12px] font-medium text-emerald-500 transition-colors hover:bg-emerald-500/25"
                >
                  <Check size={13} aria-hidden="true" />
                  <span>Save</span>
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
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                >
                  <X size={12.5} aria-hidden="true" />
                  <span>Clear</span>
                </button>
              )}
            </div>

            <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
              Buat API key gratis di Google AI Studio (
              <code className="font-mono">aistudio.google.com/apikey</code>),
              lalu tempel di sini untuk mengaktifkan Ask Gemini.
            </p>
          </div>

          {/* Google Calendar (.ics Feed) */}
          <div className="space-y-2.5 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Calendar
                  size={15}
                  className="shrink-0 text-[var(--text-secondary)]"
                  aria-hidden="true"
                />
                <label
                  htmlFor={calendarInputId}
                  className="text-[13.5px] font-medium text-[var(--text-primary)]"
                >
                  Google Calendar (.ics Feed)
                </label>
                <span
                  className={[
                    "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10.5px] font-medium",
                    calendarConfigured
                      ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-500"
                      : "border-[var(--border-card)] bg-[var(--bg-badge)] text-[var(--text-secondary)]",
                  ].join(" ")}
                >
                  {calendarConfigured ? "Configured" : "Not configured"}
                </span>
              </div>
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
                    "h-9 w-full select-text rounded-lg border bg-[var(--bg-segment-track)] pr-9 pl-3 font-mono text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none",
                    !calendarValid
                      ? "border-red-500/60 focus:border-red-500"
                      : "border-[var(--border-card)] focus:border-[var(--border-strong)]",
                  ].join(" ")}
                />
                <button
                  type="button"
                  aria-label={
                    showCalendarUrl ? "Hide calendar URL" : "Show calendar URL"
                  }
                  title={showCalendarUrl ? "Hide" : "Show"}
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
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg border border-emerald-500/40 bg-emerald-500/15 px-3 text-[12px] font-medium text-emerald-500 transition-colors hover:bg-emerald-500/25"
                >
                  <Check size={13} aria-hidden="true" />
                  <span>Save</span>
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
                  className="inline-flex h-9 shrink-0 cursor-pointer items-center gap-1 rounded-lg border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                >
                  <X size={12.5} aria-hidden="true" />
                  <span>Clear</span>
                </button>
              )}
            </div>

            {!calendarValid && (
              <p className="flex items-center gap-1.5 text-[11.5px] text-red-400">
                <AlertCircle size={12.5} aria-hidden="true" />
                <span>
                  URL harus diawali <code className="font-mono">http://</code>{" "}
                  atau <code className="font-mono">https://</code> dan
                  mengandung <code className="font-mono">.ics</code>.
                </span>
              </p>
            )}

            <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
              Buka Google Calendar di web → Settings → pilih kalender →
              Integrate calendar → salin &apos;Secret address in iCal
              format&apos;, lalu tempel di sini.
            </p>
          </div>
        </SettingCard>
      </section>

      {/* Section 4: Hotkeys (Read-only keycap list synced with actual registrations) */}
      <section id="general-hotkeys" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title="Hotkeys" />
        <SettingCard>
          <div className="flex items-start gap-3 px-4 py-3">
            <Keyboard
              size={15}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <p className="text-[12px] text-[var(--text-secondary)]">
              Active global shortcuts registered by{" "}
              <code className="font-mono">lyco-shell</code>.
            </p>
          </div>
          {ACTIVE_HOTKEYS.map((item) => (
            <div
              key={item.action}
              className="flex items-center justify-between gap-4 px-4 py-2.5"
            >
              <div className="min-w-0">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  {item.action}
                </div>
                <div className="text-[11px] text-[var(--text-muted)]">
                  {item.scope}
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
                    <kbd className="rounded border border-[var(--border-card)] bg-[var(--bg-kbd)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--text-primary)]">
                      {keyCap}
                    </kbd>
                  </span>
                ))}
              </div>
            </div>
          ))}
        </SettingCard>
      </section>

      {/* Section 4: Config & System */}
      <section id="general-system" className="scroll-mt-5 space-y-2.5">
        <SectionTitle title="Config & System" />
        <SettingCard>
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <FileCode2
                  size={15}
                  className="shrink-0 text-[var(--text-secondary)]"
                  aria-hidden="true"
                />
                <span className="text-[13px] font-medium text-[var(--text-primary)]">
                  Active config.toml
                </span>
                <span className="inline-flex items-center gap-1 rounded-full border border-[var(--border-card)] bg-[var(--bg-badge)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--text-secondary)]">
                  <CheckCircle2 size={10} aria-hidden="true" />
                  {config.fileExists ? "Loaded" : "Defaults"}
                </span>
              </div>
              <p
                title={config.configPath}
                className="mt-1 truncate font-mono text-[11.5px] text-[var(--text-secondary)]"
              >
                {config.configPath}
              </p>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                onClick={onOpenConfigFolder}
                className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:border-[var(--border-strong)] hover:bg-[var(--bg-control-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <FolderOpen size={12.5} aria-hidden="true" />
                <span>Open Config Folder</span>
              </button>
              <button
                type="button"
                aria-label="Reload configuration and module status"
                onClick={onReload}
                className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:border-[var(--border-strong)] hover:bg-[var(--bg-control-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <RefreshCw size={12.5} aria-hidden="true" />
                <span>Reload</span>
              </button>
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                Windows Taskbar Pin Sync
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {config.pinnedAppsCount} manual pin
                {config.pinnedAppsCount === 1 ? "" : "s"} in config.toml ·{" "}
                {config.hiddenTaskbarPinsCount === 0
                  ? "All pinned Windows Taskbar shortcuts are synced."
                  : `${config.hiddenTaskbarPinsCount} unpinned Taskbar shortcut(s) hidden from auto-sync.`}
              </p>
            </div>
            <button
              type="button"
              disabled={config.hiddenTaskbarPinsCount === 0}
              onClick={() => onUpdate({ clearHiddenTaskbarPins: true })}
              className={[
                "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border px-2.5 text-[12px] font-medium transition-colors duration-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
                config.hiddenTaskbarPinsCount > 0
                  ? "cursor-pointer border-[var(--border-card)] bg-[var(--bg-control)] text-[var(--text-primary)] hover:border-[var(--border-strong)] hover:bg-[var(--bg-control-hover)]"
                  : "cursor-not-allowed border-[var(--border-subtle)] bg-[var(--bg-control-disabled)] text-[var(--text-muted)]",
              ].join(" ")}
            >
              <RotateCcw size={12} aria-hidden="true" />
              <span>Restore Pins</span>
            </button>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5">
            <div>
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                Reset to Defaults
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Restore all Shell and Notch settings in{" "}
                <code className="font-mono">config.toml</code> back to factory
                defaults.
              </p>
            </div>

            {confirmReset ? (
              <div className="flex shrink-0 items-center gap-2">
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => setConfirmReset(false)}
                  className="inline-flex h-8 cursor-pointer items-center rounded-md border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-control-hover)] hover:text-[var(--text-primary)]"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  disabled={saving}
                  onClick={handleConfirmReset}
                  className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md border border-red-500/40 bg-red-500/15 px-3 text-[12px] font-medium text-red-400 transition-colors hover:bg-red-500/25"
                >
                  <RotateCcw size={12} aria-hidden="true" />
                  <span>Confirm Reset</span>
                </button>
              </div>
            ) : (
              <button
                type="button"
                disabled={saving}
                onClick={() => setConfirmReset(true)}
                className="inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:border-red-500/40 hover:text-red-400 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
              >
                <RotateCcw size={12} aria-hidden="true" />
                <span>Reset to Defaults</span>
              </button>
            )}
          </div>
        </SettingCard>
      </section>
    </div>
  );
}
