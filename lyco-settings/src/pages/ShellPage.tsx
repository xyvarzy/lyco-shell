import { useId } from "react";
import {
  SectionTitle,
  SegmentedControl,
  SettingCard,
  ToggleSwitch,
} from "../components/ui";
import type { LocalizedStrings } from "../i18n";
import type {
  ConfigPayload,
  DockMagnification,
  DockSize,
  DockTheme,
  DockVisibilityMode,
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

interface ShellPageProps {
  config: ConfigPayload;
  moduleStatus: ModuleStatusPayload;
  strings: LocalizedStrings;
  onUpdate: (patch: SaveConfigInput) => void;
}

export function ShellPage({
  config,
  moduleStatus,
  strings,
  onUpdate,
}: ShellPageProps) {
  const t = strings;
  const s = t.shell;
  const sec = t.nav.shell.sections;

  const dockEnableLabelId = useId();
  const switcherScrimLabelId = useId();
  const stageManagerLabelId = useId();

  const shellInstalled = moduleStatus.shellInstalled;
  const shellRunning = moduleStatus.shellRunning;
  const controlsLocked = !shellInstalled;

  const dockMagnification = config.dockMagnification ?? 50;
  const dockSize = config.dockSize ?? "small";
  const dockVisibility: DockVisibilityMode =
    config.dockVisibility ?? "always_show";

  const visibilityOptions: ReadonlyArray<{
    value: DockVisibilityMode;
    label: string;
  }> = [
    { value: "always_show", label: s.visibilityModes.always_show.label },
    { value: "smart_hide", label: s.visibilityModes.smart_hide.label },
    { value: "auto_hide", label: s.visibilityModes.auto_hide.label },
  ];

  const themeOptions: ReadonlyArray<{ value: DockTheme; label: string }> = [
    { value: "dark", label: s.dockThemes.dark.label },
    { value: "light", label: s.dockThemes.light.label },
    { value: "acrylic", label: s.dockThemes.acrylic.label },
    { value: "translucent", label: s.dockThemes.translucent.label },
  ];

  const sizeOptions: ReadonlyArray<{ value: DockSize; label: string }> = [
    { value: "small", label: s.dockSizes.small },
    { value: "medium", label: s.dockSizes.medium },
    { value: "large", label: s.dockSizes.large },
  ];

  const activeVisibilityMeta = s.visibilityModes[dockVisibility];
  const activeThemeMeta = s.dockThemes[config.dockTheme] ?? s.dockThemes.dark;

  return (
    <div className="space-y-8 pb-8">
      <div>
        <h1 className="text-[19px] font-semibold tracking-tight text-[var(--text-primary)]">
          {s.title}
        </h1>
        <p className="mt-1 text-[12.5px] text-[var(--text-secondary)]">
          {s.subtitle}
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

      {!shellInstalled && (
        <div
          role="status"
          className="border-l-2 border-[var(--border-banner-warn)] py-1 pl-3 text-[12px] text-[var(--text-banner-warn)]"
        >
          <span className="font-medium">{t.general.notDetectedTitle}</span>{" "}
          {s.notDetectedBody}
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
        <SectionTitle title={sec["shell-dock"]} />
        <SettingCard>
          <div className="flex items-start justify-between gap-6 py-3.5">
            <div>
              <div
                id={dockEnableLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {s.enableDock}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {s.enableDockDesc}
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

          <div className="py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {s.dockVisibility}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {activeVisibilityMeta.summary}
              </p>
            </div>
            <div className="mt-3">
              <SegmentedControl
                fullWidth
                ariaLabel={s.dockVisibilityAria}
                options={visibilityOptions}
                value={dockVisibility}
                disabled={controlsLocked || !config.dockEnabled}
                onChange={(next) => onUpdate({ dockVisibility: next })}
              />
            </div>
          </div>

          <div className="py-3.5">
            <div className="flex items-center justify-between gap-2">
              <div>
                <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  {s.dockTheme}
                </div>
                <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                  {s.dockThemeDesc}
                </p>
              </div>
              <kbd className="rounded bg-[var(--bg-kbd)] px-1.5 py-0.5 font-mono text-[10.5px] text-[var(--text-muted)]">
                Ctrl+Shift+Alt+D
              </kbd>
            </div>

            <div className="mt-3">
              <SegmentedControl
                fullWidth
                ariaLabel={s.dockThemeAria}
                options={themeOptions}
                value={config.dockTheme}
                disabled={controlsLocked}
                onChange={(next) => onUpdate({ dockTheme: next })}
              />
            </div>

            <div className="mt-3 flex items-center justify-between gap-4 pt-0.5">
              <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {activeThemeMeta.summary}
              </p>

              <div
                aria-hidden="true"
                className={[
                  "flex h-8 shrink-0 items-center gap-2 rounded-lg px-2.5 transition-colors duration-150",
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
                        "h-3 w-3 rounded-[3px]",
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

          <div className="py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {s.magnification}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {s.magnificationDesc}
              </p>
            </div>
            <div className="mt-3">
              <SegmentedControl
                fullWidth
                ariaLabel={s.magnificationAria}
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

          <div className="py-3.5">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                {s.dockSize}
              </div>
              <p className="mt-0.5 text-[12px] text-[var(--text-secondary)]">
                {s.dockSizeDesc}
              </p>
            </div>
            <div className="mt-3">
              <SegmentedControl
                fullWidth
                ariaLabel={s.dockSizeAria}
                options={sizeOptions}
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
        <SectionTitle title={sec["shell-switcher"]} />
        <SettingCard>
          <div className="flex items-start justify-between gap-6 py-3.5">
            <div>
              <div
                id={switcherScrimLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {s.switcherFade}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {s.switcherFadeDesc}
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
        <SectionTitle title={sec["shell-stage-manager"]} />
        <SettingCard>
          <div className="flex items-start justify-between gap-6 py-3.5">
            <div>
              <div
                id={stageManagerLabelId}
                className="text-[13.5px] font-medium text-[var(--text-primary)]"
              >
                {s.stagingTitle}
              </div>
              <p className="mt-0.5 text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {s.stagingDescPrefix}{" "}
                <kbd className="rounded bg-[var(--bg-kbd)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--text-secondary)]">
                  Ctrl+Shift+Alt+S
                </kbd>{" "}
                {s.stagingDescSuffix}
              </p>
            </div>
            <div className="pt-0.5">
              <ToggleSwitch
                id="shell-stage-manager-switch"
                labelledBy={stageManagerLabelId}
                checked={config.stageManagerEnabled ?? false}
                disabled={controlsLocked}
                onChange={(next) => onUpdate({ stageManagerEnabled: next })}
              />
            </div>
          </div>
        </SettingCard>
      </section>
    </div>
  );
}
