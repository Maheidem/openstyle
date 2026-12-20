import { cn } from "@renderer/lib/utils";
import type * as React from "react";

const BAR_SPECS = [
  { id: "b1", heightClass: "h-2.5", delay: "0ms" },
  { id: "b2", heightClass: "h-4", delay: "160ms" },
  { id: "b3", heightClass: "h-5", delay: "320ms" },
  { id: "b4", heightClass: "h-3.5", delay: "120ms" },
  { id: "b5", heightClass: "h-2.5", delay: "260ms" },
] as const;

/**
 * 5-bar Coral live audio equalizer (Design System v1.0 Coral Fence).
 * Strictly reserved for active audio capture (dictation or live meeting).
 * Honors prefers-reduced-motion via globals.css.
 */
export function LiveEqualizer({
  paused = false,
  className,
  ...props
}: React.HTMLAttributes<HTMLSpanElement> & {
  paused?: boolean;
}): React.JSX.Element {
  return (
    <span
      data-slot="live-equalizer"
      data-paused={paused ? "true" : undefined}
      aria-hidden="true"
      className={cn(
        "inline-flex h-5 items-center gap-[2.5px] shrink-0",
        className,
      )}
      {...props}
    >
      {BAR_SPECS.map((bar) => (
        <span
          key={bar.id}
          className={cn(
            "w-[2.5px] rounded-full transition-colors",
            bar.heightClass,
            paused
              ? "bg-[var(--feedback-warning)] scale-y-[0.38]"
              : "os-eq-bar bg-[var(--live-brand)]",
          )}
          style={paused ? undefined : { animationDelay: bar.delay }}
        />
      ))}
    </span>
  );
}
