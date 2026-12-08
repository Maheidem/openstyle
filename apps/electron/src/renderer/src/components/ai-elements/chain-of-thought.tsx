/**
 * Vercel AI Elements `ChainOfThought` primitive built on Radix Collapsible.
 * Surfaces the RAG tool trace and research iterations cleanly on every answer.
 */
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@renderer/components/ui/collapsible";
import { cn } from "@renderer/lib/utils";
import { ChevronDown, Search } from "lucide-react";
import type { ComponentProps } from "react";

export function ChainOfThought({
  className,
  ...props
}: ComponentProps<typeof Collapsible>): React.JSX.Element {
  return <Collapsible className={cn("w-full", className)} {...props} />;
}

export function ChainOfThoughtHeader({
  className,
  children,
  ...props
}: ComponentProps<typeof CollapsibleTrigger>): React.JSX.Element {
  return (
    <CollapsibleTrigger
      data-testid="meeting-ask-trail"
      className={cn(
        "group/cot text-muted-foreground hover:bg-muted hover:text-foreground inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] transition-colors",
        className,
      )}
      {...props}
    >
      <Search className="size-3 shrink-0" aria-hidden="true" />
      <span>{children}</span>
      <ChevronDown
        className="size-3 shrink-0 transition-transform duration-150 group-data-[state=open]/cot:rotate-180"
        aria-hidden="true"
      />
    </CollapsibleTrigger>
  );
}

export function ChainOfThoughtContent({
  className,
  ...props
}: ComponentProps<typeof CollapsibleContent>): React.JSX.Element {
  return (
    <CollapsibleContent
      className={cn(
        "border-border/70 bg-muted/30 text-muted-foreground mt-1.5 flex flex-col gap-1 rounded-lg border px-3 py-2 text-[11.5px]",
        className,
      )}
      {...props}
    />
  );
}
