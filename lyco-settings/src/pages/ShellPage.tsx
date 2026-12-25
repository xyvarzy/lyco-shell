import { useId } from "react";
import { AlertCircle, Layers } from "lucide-react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type {
  ConfigPayload,
  DockMagnification,
  DockSize,
  DockTheme,
  ModuleStatusPayload,
  SaveConfigInput,
} from "../types";

type DockMagnificationKey = "0" | "25" | "50" | "75" | "100";

const DOCK_MAGNIFICATIONS: ReadonlyArray<{
  value: DockMagnificationKey;
  label: string;
}> = [
  { value: "0", label: "0%" },
  { value: "25", label: "25%" },
  { value: "50", label: "50%" },
  { value: "75", label: "75%" },
  { value: "100", label: "100%" },
];

const DOCK_SIZES: ReadonlyArray<{
  value: DockSize;
  label: string;
}> = [
  { value: "small", label: "Small" },
  { value: "medium", label: "Medium" },
  { value: "large", label: "Large" },
];

const DOCK_THEMES: ReadonlyArray<{
  value: DockTheme;
  label: string;
  summary: string;
}> = [
  {
    value: "dark",
    label: "Dark",
    summary:
      "Semi-opaque #141416 monochrome surface (~82% opacity) with crisp light accents.",
  },
  {
    value: "light",
    label: "Light",
    summary:
      "High-contrast #F2F2F5 light surface (~85% opacity) with dark ink indicators.",
  },
  {
    value: "acrylic",
    label: "Acrylic",
    summary:
      "Translucent frosted tint with a soft top inner highlight and subtle hairline border.",
  },
  {
    value: "translucent",
    label: "Translucent",
    summary:
      "Zero-fill transparent dock showing only icons, dividers, and running dots.",
  },
];

interface ShellPageProps {
  config: ConfigPayload;
  moduleStatus: ModuleStatusPayload;
  onUpdate: (patch: SaveConfigInput) => void;
}

export function ShellPage({
  config,
  moduleStatus,
  onUpdate,
}: ShellPageProps) {
  const dockEnableLabelId = useId();
  const switcherScrimLabelId = useId();

  const shellInstalled = moduleStatus.shellInstalled;
  const shellRunning = moduleStatus.shellRunning;
  const controlsLocked = !shellInstalled;

  const dockMagnification = config.dockMagnification ?? 50;
  const dockSize = config.dockSize ?? "small";
  const activeThemeMeta =
    DOCK_THEMES.find((t) => t.value === config.dockTheme) ?? DOCK_THEMES[0];

  return (
    <div className="space-y-6 pb-8">
      <div>
        <div className="flex items-center gap-2.5">
          <h1 className="text-[18px] font-semibold tracking-tight text-[var(--text-primary)]">
            Shell
          </h1>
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
        <p className="mt-0.5 text-[12.5px] text-[var(--text-secondary)]">
          Configure Dock, App Switcher, and Stage Manager. Changes apply live
          and save automatically.
        </p>
      </div>

      {/* Not Installed Banner */}
      {!shellInstalled && (
        <div
          role="status"
          className="flex items-start gap-2.5 rounded-[10px] border border-[var(--border-banner-warn)] bg-[var(--bg-banner-warn)] px-3.5 py-3 text-[12px] text-[var(--text-banner-warn)]"
        >
          <AlertCircle size={15} className="mt-0.5 shrink-0" aria-hidden="true" />
          <div>
            <span className="font-medium">lyco-shell.exe not detected.</span>{" "}
            Place <code className="font-mono">lyco-shell.exe</code> beside{" "}
            <code className="font-mono">lyco-settings.exe</code> or in{" "}
            <code className="font-mono">C:\Program Files\lyco-shell\</code> to
            unlock Shell controls.
          </div>
        </div>
      )}

      {/* Sub-section 1: Dock */}
      <section
        id="shell-dock"
        aria-disabled={controlsLocked}
        className={[
          "scroll-mt-5 space-y-2.5",
          controlsLocked ? "opacity-60" : "",
        ].join(" ")}
      >
        <SectionTitle title="Dock" />
        <SettingCard>
          <div className="flex items-start justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={dockEnableLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Enable Dock
              </div>
              <p className="mt-1 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Replaces the Windows Taskbar with the Intellihide Floating
                Bottom Dock. Turning this off automatically restores the native
                Windows Taskbar and adjusts tray popup anchors.
              </p>
            </div>
            <div className="pt-0.5">
              <ToggleSwitch
                id="shell-dock-enabled-switch"
                labelledBy={dockEnableLabelId}
                checked={config.dockEnabled}
                disabled={controlsLocked}
                onChange={(next) => onUpdate({ dockEnabled: next })}
              />
            </div>
          </div>

          <div className="p-4">
            <div className="flex items-center justify-between gap-2">
              <div>
                <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  Dock Theme
                </div>
                <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                  Select the surface finish for the bottom pill and tray drawer.
                </p>
              </div>
              <kbd className="rounded border border-[var(--border-card)] bg-[var(--bg-kbd)] px-1.5 py-0.5 font-mono text-[10.5px] text-[var(--text-secondary)]">
                Ctrl+Shift+Alt+D
              </kbd>
            </div>

            <div className="mt-3.5">
              <SegmentedControl
                ariaLabel="Dock Theme"
                options={DOCK_THEMES}
                value={config.dockTheme}
                disabled={controlsLocked}
                onChange={(next) => onUpdate({ dockTheme: next })}
              />
            </div>

            <div className="mt-3 flex items-center justify-between gap-4 px-0.5 pt-1">
              <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {activeThemeMeta.summary}
              </p>

              <div
                aria-hidden="true"
                className={[
                  "flex h-9 shrink-0 items-center gap-2 rounded-lg px-3 transition-colors duration-150",
                  config.dockTheme === "dark" &&
                    "border border-white/[0.12] bg-[#141416]/95",
                  config.dockTheme === "light" &&
                    "border border-black/15 bg-[#F2F2F5]",
                  config.dockTheme === "acrylic" &&
                    "border border-white/[0.16] bg-zinc-800/60",
                  config.dockTheme === "translucent" &&
                    "border border-dashed border-[var(--border-strong)] bg-transparent",
                ]
                  .filter(Boolean)
                  .join(" ")}
              >
                {[0, 1, 2].map((dot) => (
                  <span key={dot} className="flex flex-col items-center gap-0.5">
                    <span
                      className={[
                        "h-3.5 w-3.5 rounded-[4px]",
                        config.dockTheme === "light"
                          ? "bg-zinc-800"
                          : config.dockTheme === "translucent"
                            ? "bg-[var(--text-primary)]"
                            : "bg-zinc-200",
                      ].join(" ")}
                    />
                    <span
                      className={[
                        "h-1 w-1 rounded-full",
                        dot === 0
                          ? config.dockTheme === "light"
                            ? "bg-zinc-900"
                            : config.dockTheme === "translucent"
                              ? "bg-[var(--text-primary)]"
                              : "bg-white"
                          : "opacity-0",
                      ].join(" ")}
                    />
                  </span>
                ))}
              </div>
            </div>
          </div>

          <div className="p-4">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Magnification
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Hover zoom intensity for dock icons. Set to 0% to disable
                magnification.
              </p>
            </div>
            <div className="mt-3.5">
              <SegmentedControl
                ariaLabel="Dock Magnification"
                options={DOCK_MAGNIFICATIONS}
                value={String(dockMagnification) as DockMagnificationKey}
                disabled={controlsLocked}
                onChange={(next) =>
                  onUpdate({
                    dockMagnification: Number(next) as DockMagnification,
                  })
                }
              />
            </div>
          </div>

          <div className="p-4">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Dock Size
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                Adjusts icon size, pill height, and reserved bottom work area.
              </p>
            </div>
            <div className="mt-3.5">
              <SegmentedControl
                ariaLabel="Dock Size"
                options={DOCK_SIZES}
                value={dockSize}
                disabled={controlsLocked}
                onChange={(next) => onUpdate({ dockSize: next })}
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Sub-section 2: App Switcher */}
      <section
        id="shell-switcher"
        aria-disabled={controlsLocked}
        className={[
          "scroll-mt-5 space-y-2.5",
          controlsLocked ? "opacity-60" : "",
        ].join(" ")}
      >
        <SectionTitle title="App Switcher" />
        <SettingCard>
          <div className="flex items-start justify-between gap-4 px-4 py-3.5">
            <div>
              <div
                id={switcherScrimLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                Switcher Dark Fade / Backdrop
              </div>
              <p className="mt-1 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Draws a subtle horizontal dark gradient backdrop behind the left
                Alt+Tab app switcher strip for extra contrast. Turn off for a
                fully transparent background behind the cards.
              </p>
            </div>
            <div className="pt-0.5">
              <ToggleSwitch
                id="shell-switcher-scrim-switch"
                labelledBy={switcherScrimLabelId}
                checked={config.switcherScrimEnabled}
                disabled={controlsLocked}
                onChange={(next) => onUpdate({ switcherScrimEnabled: next })}
              />
            </div>
          </div>
        </SettingCard>
      </section>

      {/* Sub-section 3: Stage Manager */}
      <section
        id="shell-stage-manager"
        aria-disabled={controlsLocked}
        className={[
          "scroll-mt-5 space-y-2.5",
          controlsLocked ? "opacity-60" : "",
        ].join(" ")}
      >
        <SectionTitle title="Stage Manager" />
        <SettingCard>
          <div className="flex items-start gap-3 px-4 py-3.5">
            <Layers
              size={16}
              className="mt-0.5 shrink-0 text-[var(--text-secondary)]"
              aria-hidden="true"
            />
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Dual-Swap Window Staging
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                Toggle Stage Manager anytime via{" "}
                <kbd className="rounded border border-[var(--border-card)] bg-[var(--bg-kbd)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--text-primary)]">
                  Ctrl+Shift+Alt+S
                </kbd>{" "}
                or the Dock right-click menu. Staged windows persist safely to
                disk and restore automatically on exit or crash recovery.
              </p>
            </div>
          </div>
        </SettingCard>
      </section>
    </div>
  );
}
