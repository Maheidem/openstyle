/**
 * Vercel AI Elements `InlineCitation` primitive adapted to Radix Popover so
 * clicking a citation opens the exact RAG snippet in place without leaving the
 * conversation, with an explicit "Open in meeting" action.
 */
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@renderer/components/ui/popover";
import { cn } from "@renderer/lib/utils";
import type { ComponentProps } from "react";

export function InlineCitation({
  open,
  onOpenChange,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      {children}
    </Popover>
  );
}

export function InlineCitationTrigger({
  className,
  ...props
}: ComponentProps<typeof PopoverTrigger>): React.JSX.Element {
  return (
    <PopoverTrigger asChild>
      <button
        type="button"
        className={cn(
          "border-border/80 bg-muted/80 text-muted-foreground mono mx-0.5 inline-flex items-center gap-1 rounded-md border px-1.5 py-0 align-baseline text-[10.5px] leading-tight transition-colors",
          "hover:border-primary/40 hover:bg-primary/10 hover:text-foreground",
          "focus-visible:ring-ring/50 focus-visible:ring-[2px] focus-visible:outline-none",
          "data-[state=open]:border-primary/50 data-[state=open]:bg-primary/10 data-[state=open]:text-foreground",
          className,
        )}
        {...props}
      />
    </PopoverTrigger>
  );
}

export function InlineCitationCard({
  className,
  ...props
}: ComponentProps<typeof PopoverContent>): React.JSX.Element {
  return (
    <PopoverContent
      align="start"
      sideOffset={6}
      data-testid="meeting-ask-cite-popover"
      className={cn(
        "w-80 max-w-[calc(100vw-2rem)] gap-2 p-3 text-left",
        className,
      )}
      {...props}
    />
  );
}

export function InlineCitationQuote({
  className,
  ...props
}: ComponentProps<"blockquote">): React.JSX.Element {
  return (
    <blockquote
      className={cn(
        "border-primary/40 bg-muted/50 text-foreground/90 m-0 rounded-r-md border-l-2 px-2.5 py-1.5 text-[12px] leading-relaxed break-words",
        className,
      )}
      {...props}
    />
  );
}
