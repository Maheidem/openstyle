import { cn } from "@renderer/lib/utils";
import type * as React from "react";

const SIZE_CLASSES = {
  sm: "size-6 rounded-[6px]",
  md: "size-7 rounded-[7px]",
  lg: "size-9 rounded-[9px]",
} as const;

/**
 * Canonical Openstyle Brand Mark (Design System v1.0):
 * 5 waveform bars in crisp ink + Coral peak dot on a charcoal tile.
 * Dark mode keeps the deep charcoal surface with a hairline border.
 */
export function OpenstyleBrandMark({
  size = "sm",
  className,
  ...props
}: React.HTMLAttributes<HTMLSpanElement> & {
  size?: keyof typeof SIZE_CLASSES;
}): React.JSX.Element {
  return (
    <span
      data-slot="brand-mark"
      aria-hidden="true"
      className={cn(
        "inline-flex shrink-0 items-center justify-center border border-transparent bg-foreground text-primary-foreground dark:border-border dark:bg-card dark:text-foreground",
        SIZE_CLASSES[size],
        className,
      )}
      {...props}
    >
      <svg
        viewBox="0 0 24 24"
        fill="none"
        className="size-[72%]"
        aria-hidden="true"
      >
        {/* 5 symmetric waveform bars */}
        <rect
          x="3.25"
          y="10.5"
          width="2.1"
          height="5.5"
          rx="1.05"
          fill="currentColor"
          opacity="0.72"
        />
        <rect
          x="7.1"
          y="7.75"
          width="2.1"
          height="11"
          rx="1.05"
          fill="currentColor"
          opacity="0.9"
        />
        <rect
          x="10.95"
          y="9.25"
          width="2.1"
          height="9.5"
          rx="1.05"
          fill="currentColor"
        />
        <rect
          x="14.8"
          y="7.75"
          width="2.1"
          height="11"
          rx="1.05"
          fill="currentColor"
          opacity="0.9"
        />
        <rect
          x="18.65"
          y="10.5"
          width="2.1"
          height="5.5"
          rx="1.05"
          fill="currentColor"
          opacity="0.72"
        />
        {/* Coral Fence peak circle */}
        <circle cx="12" cy="5.5" r="1.85" fill="var(--live-brand)" />
      </svg>
    </span>
  );
}
