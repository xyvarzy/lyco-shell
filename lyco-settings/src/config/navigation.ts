import type { SegmentDef, SegmentId } from "../types";

export const SEGMENTS: readonly SegmentDef[] = [
  {
    id: "general",
    label: "General",
    description:
      "Runtime controls, global theme, active hotkeys, and configuration tools.",
    sections: [
      { id: "general-runtime", label: "Runtime & Startup" },
      { id: "general-appearance", label: "Appearance" },
      { id: "general-integrations", label: "Integrations" },
      { id: "general-hotkeys", label: "Hotkeys" },
      { id: "general-system", label: "Config & System" },
    ],
  },
  {
    id: "shell",
    label: "Shell",
    description:
      "Dock, App Switcher, and Stage Manager synced live with config.toml.",
    sections: [
      { id: "shell-dock", label: "Dock" },
      { id: "shell-switcher", label: "App Switcher" },
      { id: "shell-stage-manager", label: "Stage Manager" },
    ],
  },
  {
    id: "notch",
    label: "Notch",
    description:
      "Top-edge interactive Dynamic Island capsule, notifications, and display.",
    sections: [
      { id: "notch-visibility", label: "Visibility & Fullscreen" },
      { id: "notch-behavior", label: "Interaction" },
      { id: "notch-notifications", label: "Notifications" },
      { id: "notch-display", label: "Display & Surface" },
    ],
  },
] as const;

export function getSegmentById(id: SegmentId): SegmentDef {
  return SEGMENTS.find((s) => s.id === id) ?? SEGMENTS[0];
}
