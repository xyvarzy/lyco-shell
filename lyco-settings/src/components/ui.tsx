import React from "react";

export interface ToggleSwitchProps {
  id: string;
  labelledBy: string;
  checked: boolean;
  disabled?: boolean;
  onChange?: (next: boolean) => void;
}

export function ToggleSwitch({
  id,
  labelledBy,
  checked,
  disabled = false,
  onChange,
}: ToggleSwitchProps) {
  return (
    <button
      id={id}
      type="button"
      role="switch"
      aria-checked={checked}
      aria-labelledby={labelledBy}
      disabled={disabled}
      onClick={() => {
        if (!disabled && onChange) {
          onChange(!checked);
        }
      }}
      style={{
        backgroundColor: checked
          ? "var(--switch-on-bg)"
          : "var(--switch-off-bg)",
        borderColor: checked
          ? "var(--switch-on-border)"
          : "var(--border-strong)",
      }}
      className={[
        "relative inline-flex h-[22px] w-[40px] shrink-0 items-center rounded-full border transition-colors duration-150",
        "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70 focus-visible:ring-offset-2 focus-visible:ring-offset-[var(--bg-card)]",
        disabled ? "cursor-not-allowed opacity-45" : "cursor-pointer",
      ].join(" ")}
    >
      <span
        aria-hidden="true"
        style={{
          backgroundColor: checked
            ? "var(--switch-on-thumb)"
            : "var(--switch-off-thumb)",
        }}
        className={[
          "pointer-events-none inline-block h-[16px] w-[16px] rounded-full transition-transform duration-150",
          checked ? "translate-x-[20px]" : "translate-x-[2px]",
        ].join(" ")}
      />
    </button>
  );
}

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

export interface SegmentedControlProps<T extends string> {
  ariaLabel: string;
  options: readonly SegmentedOption<T>[];
  value: T;
  disabled?: boolean;
  onChange?: (next: T) => void;
}

export function SegmentedControl<T extends string>({
  ariaLabel,
  options,
  value,
  disabled = false,
  onChange,
}: SegmentedControlProps<T>) {
  return (
    <div
      role="radiogroup"
      aria-label={ariaLabel}
      style={{
        gridTemplateColumns: `repeat(${options.length}, minmax(0, 1fr))`,
      }}
      className={[
        "grid gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-segment-track)] p-1",
        disabled ? "opacity-55" : "",
      ].join(" ")}
    >
      {options.map((item) => {
        const selected = value === item.value;
        return (
          <button
            key={item.value}
            type="button"
            role="radio"
            aria-checked={selected}
            disabled={disabled}
            onClick={() => {
              if (!disabled && onChange && value !== item.value) {
                onChange(item.value);
              }
            }}
            className={[
              "h-8 rounded-md text-[12px] font-medium transition-colors duration-100",
              "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
              disabled ? "cursor-not-allowed" : "cursor-pointer",
              selected
                ? "border border-[var(--border-strong)] bg-[var(--bg-segment-active)] text-[var(--text-primary)] shadow-sm"
                : disabled
                  ? "border border-transparent text-[var(--text-muted)]"
                  : "border border-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)]",
            ].join(" ")}
          >
            {item.label}
          </button>
        );
      })}
    </div>
  );
}

export function SettingCard({
  children,
  className = "",
}: {
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <div
      className={[
        "divide-y divide-[var(--border-subtle)] rounded-[10px] border border-[var(--border-card)] bg-[var(--bg-card)]",
        className,
      ].join(" ")}
    >
      {children}
    </div>
  );
}

export function SectionTitle({
  title,
  badge,
}: {
  title: string;
  badge?: string;
}) {
  return (
    <div className="flex items-center gap-2">
      <h2 className="text-[12px] font-semibold uppercase tracking-wider text-[var(--text-secondary)]">
        {title}
      </h2>
      {badge && (
        <span className="rounded border border-[var(--border-card)] bg-[var(--bg-badge)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--text-secondary)]">
          {badge}
        </span>
      )}
    </div>
  );
}
