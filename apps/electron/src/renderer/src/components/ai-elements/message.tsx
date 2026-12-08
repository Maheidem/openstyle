/**
 * Vercel AI Elements `Message` primitive adapted for Openstyle.
 * Provides distinct visual bubbles for `user` (right-aligned accent) and
 * `assistant` (left-aligned bordered card) plus a consistent action toolbar.
 */
import { cn } from "@renderer/lib/utils";
import type { ComponentProps } from "react";

export function Message({
  from,
  className,
  ...props
}: ComponentProps<"div"> & {
  from: "user" | "assistant";
}): React.JSX.Element {
  return (
    <div
      data-role={from}
      className={cn(
        "group/msg flex w-full flex-col gap-1",
        from === "user" ? "items-end" : "items-start",
        className,
      )}
      {...props}
    />
  );
}

export function MessageContent({
  from,
  className,
  ...props
}: ComponentProps<"div"> & {
  from: "user" | "assistant";
}): React.JSX.Element {
  return (
    <div
      className={cn(
        "min-w-0 break-words text-[13px] leading-[1.55]",
        from === "user"
          ? "bg-primary text-primary-foreground max-w-[75%] rounded-2xl rounded-br-sm px-3.5 py-2 shadow-xs"
          : "border-border/80 bg-card text-card-foreground w-fit max-w-[85%] rounded-2xl rounded-bl-sm border px-4 py-3 shadow-xs",
        className,
      )}
      {...props}
    />
  );
}

export function MessageActions({
  className,
  ...props
}: ComponentProps<"div">): React.JSX.Element {
  return (
    <div
      className={cn(
        "text-muted-foreground flex flex-wrap items-center gap-1.5 text-[11px]",
        className,
      )}
      {...props}
    />
  );
}

export function MessageAction({
  className,
  ...props
}: ComponentProps<"button">): React.JSX.Element {
  return (
    <button
      type="button"
      className={cn(
        "hover:bg-muted hover:text-foreground focus-visible:ring-ring/50 inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 transition-colors focus-visible:ring-[2px] focus-visible:outline-none disabled:pointer-events-none disabled:opacity-50",
        className,
      )}
      {...props}
    />
  );
}
