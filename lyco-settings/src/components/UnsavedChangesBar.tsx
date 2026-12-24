import { Check, RotateCcw } from "lucide-react";

export interface UnsavedChangesBarProps {
  visible: boolean;
  message: string;
  saving?: boolean;
  onReset: () => void;
  onApply: () => void;
}

export function UnsavedChangesBar({
  visible,
  message,
  saving = false,
  onReset,
  onApply,
}: UnsavedChangesBarProps) {
  if (!visible) return null;

  return (
    <div className="sticky bottom-3 z-20 flex items-center justify-between gap-4 rounded-xl border border-emerald-500/30 bg-[var(--bg-card)]/95 px-4 py-2.5 shadow-lg backdrop-blur-md">
      <span className="text-[12.5px] font-medium text-[var(--text-primary)]">
        {message}
      </span>
      <div className="flex items-center gap-2">
        <button
          type="button"
          disabled={saving}
          onClick={onReset}
          className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border-card)] bg-[var(--bg-canvas)] px-3 text-[12px] font-medium text-[var(--text-primary)] transition-colors duration-100 hover:bg-[var(--bg-nav-hover)] disabled:cursor-not-allowed disabled:opacity-50"
        >
          <RotateCcw size={12.5} aria-hidden="true" />
          Reset
        </button>
        <button
          type="button"
          disabled={saving}
          onClick={onApply}
          className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg bg-emerald-500 px-3.5 text-[12px] font-semibold text-zinc-950 shadow-sm transition-colors duration-100 hover:bg-emerald-400 disabled:cursor-not-allowed disabled:opacity-50"
        >
          <Check size={13} strokeWidth={2.4} aria-hidden="true" />
          {saving ? "Applying…" : "Apply"}
        </button>
      </div>
    </div>
  );
}
