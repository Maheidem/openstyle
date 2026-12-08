/**
 * Vercel AI Elements `Sources` primitive built on Radix Collapsible.
 * Renders a compact toggle pill in the assistant message footer that expands
 * into rich RAG source cards showing each cited snippet and jump button.
 */
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@renderer/components/ui/collapsible";
import { cn } from "@renderer/lib/utils";
import { BookOpen, ChevronDown } from "lucide-react";
import type { ComponentProps } from "react";

export function Sources({
  className,
  ...props
}: ComponentProps<typeof Collapsible>): React.JSX.Element {
  return <Collapsible className={cn("w-full", className)} {...props} />;
}

export function SourcesTrigger({
  count,
  label,
  className,
  ...props
}: ComponentProps<typeof CollapsibleTrigger> & {
  count: number;
  label: string;
}): React.JSX.Element {
  return (
    <CollapsibleTrigger
      data-testid="meeting-ask-sources"
      className={cn(
        "group/sources text-muted-foreground hover:bg-muted hover:text-foreground inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] font-medium transition-colors",
        className,
      )}
      data-count={count}
      {...props}
    >
      <BookOpen className="size-3 shrink-0" aria-hidden="true" />
      <span>{label}</span>
      <ChevronDown
        className="size-3 shrink-0 transition-transform duration-150 group-data-[state=open]/sources:rotate-180"
        aria-hidden="true"
      />
    </CollapsibleTrigger>
  );
}

export function SourcesContent({
  className,
  ...props
}: ComponentProps<typeof CollapsibleContent>): React.JSX.Element {
  return (
    <CollapsibleContent
      className={cn("mt-2 flex flex-col gap-2", className)}
      {...props}
    />
  );
}

export function SourceCard({
  className,
  ...props
}: ComponentProps<"div">): React.JSX.Element {
  return (
    <div
      data-testid="meeting-ask-source-card"
      className={cn(
        "border-border/70 bg-muted/35 flex flex-col gap-1.5 rounded-lg border px-3 py-2 text-[12px]",
        className,
      )}
      {...props}
    />
  );
}
