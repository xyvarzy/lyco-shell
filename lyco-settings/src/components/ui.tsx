import React, { useCallback, useLayoutEffect, useRef, useState } from "react";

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
      }}
      className={[
        "relative inline-flex h-[20px] w-[36px] shrink-0 items-center rounded-full transition-colors duration-150",
        "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70 focus-visible:ring-offset-2 focus-visible:ring-offset-[var(--bg-canvas)]",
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
          "pointer-events-none inline-block h-[14px] w-[14px] rounded-full transition-transform duration-150",
          checked ? "translate-x-[19px]" : "translate-x-[3px]",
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
  fullWidth?: boolean;
  onChange?: (next: T) => void;
}

export function SegmentedControl<T extends string>({
  ariaLabel,
  options,
  value,
  disabled = false,
  fullWidth = false,
  onChange,
}: SegmentedControlProps<T>) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const btnRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const hasMeasuredRef = useRef(false);
  const [thumb, setThumb] = useState<{
    left: number;
    width: number;
    ready: boolean;
    animate: boolean;
  }>({ left: 0, width: 0, ready: false, animate: false });

  const labelsKey = options.map((o) => o.label).join("\0");

  const measure = useCallback(
    (animate: boolean) => {
      const idx = options.findIndex((o) => o.value === value);
      const btn = idx >= 0 ? btnRefs.current[idx] : null;
      if (!btn) return;
      const nextLeft = btn.offsetLeft;
      const nextWidth = btn.offsetWidth;
      setThumb((prev) => {
        if (
          prev.ready &&
          prev.left === nextLeft &&
          prev.width === nextWidth
        ) {
          return prev;
        }
        return {
          left: nextLeft,
          width: nextWidth,
          ready: true,
          animate: prev.ready && animate,
        };
      });
    },
    [options, value],
  );

  useLayoutEffect(() => {
    measure(hasMeasuredRef.current);
    hasMeasuredRef.current = true;
  }, [measure, labelsKey, fullWidth]);

  useLayoutEffect(() => {
    const el = trackRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      measure(false);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [measure]);

  return (
    <div
      ref={trackRef}
      role="radiogroup"
      aria-label={ariaLabel}
      style={
        fullWidth
          ? { gridTemplateColumns: `repeat(${options.length}, minmax(0, 1fr))` }
          : undefined
      }
      className={[
        "relative gap-0.5 rounded-full bg-[var(--bg-segment-track)] p-[3px]",
        fullWidth ? "grid w-full" : "inline-flex w-fit max-w-full items-center",
        disabled ? "opacity-50" : "",
      ].join(" ")}
    >
      {thumb.ready && (
        <span
          aria-hidden="true"
          style={{
            transform: `translateX(${thumb.left}px)`,
            width: `${thumb.width}px`,
            transitionProperty: thumb.animate ? "transform, width" : "none",
            transitionDuration: thumb.animate ? "180ms" : "0ms",
            transitionTimingFunction: "cubic-bezier(0.22, 1, 0.36, 1)",
          }}
          className="pointer-events-none absolute top-[3px] bottom-[3px] left-0 rounded-full bg-[var(--bg-segment-active)]"
        />
      )}
      {options.map((item, idx) => {
        const selected = value === item.value;
        return (
          <button
            key={item.value}
            ref={(el) => {
              btnRefs.current[idx] = el;
            }}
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
              "relative z-10 inline-flex h-7 shrink-0 items-center justify-center whitespace-nowrap rounded-full px-3 text-[12px] font-medium transition-colors duration-150",
              "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-400/70",
              disabled ? "cursor-not-allowed" : "cursor-pointer",
              selected
                ? "text-[var(--segment-active-text)]"
                : disabled
                  ? "text-[var(--text-muted)]"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]",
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
        "divide-y divide-[var(--border-subtle)] border-t border-[var(--border-subtle)]",
        className,
      ].join(" ")}
    >
      {children}
    </div>
  );
}

export function SectionTitle({ title }: { title: string }) {
  return (
    <h2 className="text-[12.5px] font-medium text-[var(--text-secondary)]">
      {title}
    </h2>
  );
}
