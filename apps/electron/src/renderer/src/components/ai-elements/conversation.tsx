/**
 * Vercel AI Elements `Conversation` primitive adapted for Openstyle.
 * Uses `use-stick-to-bottom` so streaming auto-scrolls smoothly while
 * respecting manual scroll-up and surfacing a floating jump-to-bottom button.
 */
import { Button } from "@renderer/components/ui/button";
import { cn } from "@renderer/lib/utils";
import { ArrowDown } from "lucide-react";
import type { ComponentProps } from "react";
import { useCallback } from "react";
import { StickToBottom, useStickToBottomContext } from "use-stick-to-bottom";

export type ConversationProps = ComponentProps<typeof StickToBottom>;

export function Conversation({
  className,
  ...props
}: ConversationProps): React.JSX.Element {
  return (
    <StickToBottom
      className={cn("relative flex-1 overflow-y-hidden", className)}
      initial="instant"
      resize="smooth"
      role="log"
      {...props}
    />
  );
}

export type ConversationContentProps = ComponentProps<
  typeof StickToBottom.Content
>;

export function ConversationContent({
  className,
  scrollClassName,
  ...props
}: ConversationContentProps): React.JSX.Element {
  return (
    <StickToBottom.Content
      scrollClassName={cn("overflow-y-auto", scrollClassName)}
      className={cn(
        "mx-auto flex w-full max-w-3xl flex-col gap-3.5 px-4 py-3",
        className,
      )}
      {...props}
    />
  );
}

export function ConversationScrollButton({
  className,
  label,
  ...props
}: Omit<ComponentProps<typeof Button>, "onClick"> & {
  label: string;
}): React.JSX.Element | null {
  const { isAtBottom, scrollToBottom } = useStickToBottomContext();
  const handleScrollToBottom = useCallback(() => {
    void scrollToBottom();
  }, [scrollToBottom]);

  if (isAtBottom) return null;

  return (
    <Button
      type="button"
      variant="outline"
      size="icon"
      aria-label={label}
      title={label}
      onClick={handleScrollToBottom}
      data-testid="meeting-ask-scroll-bottom"
      className={cn(
        "bg-background/95 hover:bg-muted absolute bottom-3 left-1/2 z-10 size-8 -translate-x-1/2 rounded-full shadow-md backdrop-blur-xs",
        className,
      )}
      {...props}
    >
      <ArrowDown className="size-4" aria-hidden="true" />
    </Button>
  );
}
