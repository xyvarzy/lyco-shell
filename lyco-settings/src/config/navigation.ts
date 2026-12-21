import type { SegmentDef, SegmentId } from "../types";

export const SEGMENTS: readonly SegmentDef[] = [
  {
    id: "general",
    label: "General",
    description:
      "Runtime configuration status, Taskbar pin sync, and safety safeguards.",
    sections: [],
  },
  {
    id: "shell",
    label: "Shell",
    description:
      "Core lyco-shell modules synced atomically with config.toml.",
    sections: [
      { id: "shell-dock", label: "Dock" },
      { id: "shell-stage-manager", label: "Stage Manager" },
    ],
  },
  {
    id: "notch",
    label: "Notch",
    badge: "Soon",
    description:
      "Top-edge interactive capsule scaffold for the upcoming lyco-notch module.",
    sections: [
      { id: "notch-layout-size", label: "Layout & Size" },
      { id: "notch-appearance", label: "Appearance" },
      { id: "notch-floating-behavior", label: "Floating & Behavior" },
      { id: "notch-todo-list", label: "Todo List" },
    ],
  },
] as const;

export function getSegmentById(id: SegmentId): SegmentDef {
  return SEGMENTS.find((s) => s.id === id) ?? SEGMENTS[0];
}
