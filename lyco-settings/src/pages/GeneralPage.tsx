import {
  CheckCircle2,
  FileCode2,
  Gamepad2,
  LifeBuoy,
  RefreshCw,
  RotateCcw,
  SunMoon,
} from "lucide-react";
import { SectionTitle, SegmentedControl, SettingCard } from "../components/ui";
import type { ConfigPayload, SaveConfigInput, SettingsTheme } from "../types";

const APPEARANCE_OPTIONS = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
] as const;

interface GeneralPageProps {
  config: ConfigPayload;
  settingsTheme: SettingsTheme;
  onChangeSettingsTheme: (theme: SettingsTheme) => void;
  onReload: () => void;
  onUpdate: (patch: SaveConfigInput) => void;
}

export function GeneralPage({
  config,
  settingsTheme,
  onChangeSettingsTheme,
  onReload,
  onUpdate,
}: GeneralPageProps) {
  return (
    <div className="space-y-5 pb-4">
      <div>
        <h1 className="text-[18px] font-semibold tracking-tight text-[var(--text-primary)]">
          General
        </h1>
        <p className="mt-0.5 text-[12.5px] text-[var(--text-secondary)]">
          Appearance preferences, configuration status, and safety safeguards.
        </p>
      </div>

      {/* Appearance (Dark / Light) */}
      <div className="space-y-2.5">
        <SectionTitle title="Appearance" />
        <SettingCard>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div className="flex items-start gap-3">
              <SunMoon
                size={16}
                className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
                aria-hidden="true"
              />
              <div>
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  Settings Theme
                </div>
                <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                  Switch lyco-settings between monochrome Dark and Light mode.
                </p>
              </div>
            </div>
            <div className="w-[152px] shrink-0">
              <SegmentedControl
                ariaLabel="Settings Appearance"
                options={APPEARANCE_OPTIONS}
                value={settingsTheme}
                onChange={onChangeSettingsTheme}
              />
            </div>
          </div>
        </SettingCard>
      </div>

      {/* Config & Taskbar Pins Status */}
      <div className="space-y-2.5">
        <SectionTitle title="Configuration & Sync" />
        <SettingCard>
          <div className="flex items-center justify-between gap-3 px-4 py-3.5">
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

            <button
              type="button"
              aria-label="Reload configuration and module status"
              onClick={onReload}
              className="inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-card)] bg-[var(--bg-control)] px-2.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:border-[var(--border-strong)] hover:bg-[var(--bg-control-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70"
            >
              <RefreshCw size={12.5} aria-hidden="true" />
              <span>Reload</span>
            </button>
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
        </SettingCard>
      </div>

      {/* Fullscreen & Recovery */}
      <div className="space-y-2.5">
        <SectionTitle title="Fullscreen & Recovery" />
        <SettingCard>
          <div className="flex items-start gap-3 px-4 py-3.5">
            <Gamepad2
              size={16}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div>
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                Fullscreen Game Hands-Off
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Automatically detects exclusive and borderless fullscreen games
                or 3D apps, immediately hiding the Dock and pausing window
                staging with zero render-loop overhead.
              </p>
            </div>
          </div>

          <div className="flex items-start gap-3 px-4 py-3.5">
            <LifeBuoy
              size={16}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div>
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                Unstuck Windows &amp; Safe Taskbar Restore
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Use{" "}
                <span className="font-medium text-[var(--text-primary)]">
                  Unstuck Windows
                </span>{" "}
                from the System Tray icon to recover staged or off-screen
                windows, or press{" "}
                <kbd className="rounded border border-[var(--border-card)] bg-[var(--bg-kbd)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--text-primary)]">
                  Ctrl+Shift+Alt+Q
                </kbd>{" "}
                for an immediate graceful exit.
              </p>
            </div>
          </div>
        </SettingCard>
      </div>
    </div>
  );
}
