import { Card } from "@renderer/components/ui/card";
import { LiveEqualizer } from "@renderer/components/ui/live-equalizer";
import { useElapsedClock } from "@renderer/hooks/use-elapsed-clock";
import { datedTitle } from "@renderer/lib/format";
import { useTranslation } from "react-i18next";
import { LiveChatPanel } from "./live-chat-panel";
import { LiveTranscriptPanel } from "./live-transcript-panel";
import { StatusBadge } from "./shared";

/**
 * The live view of a recording (issue #375, experimental). It fills the right
 * pane while the meeting records and the setting `live_chat_enabled` is on.
 * Left: open editorial live transcript directly on canvas. Right: live chat.
 * On a narrow pane the columns stack, transcript on top.
 */
export function LiveView({
  meetingId,
  title,
  startedAt,
  pausedAt,
}: {
  meetingId: string;
  title: string | null;
  startedAt: number | null;
  /** The time (epoch ms) of the running pause, or null. */
  pausedAt: number | null;
}): React.JSX.Element {
  const { t } = useTranslation();
  const elapsed = useElapsedClock(startedAt, pausedAt);
  const paused = pausedAt !== null;
  return (
    <div
      className="@container flex h-full min-h-[34rem] flex-col"
      data-testid="live-view"
    >
      <header className="border-border mb-5 flex min-w-0 shrink-0 flex-wrap items-center gap-3 border-b pb-4">
        <LiveEqualizer paused={paused} />
        <h2
          className="display min-w-0 flex-1 truncate text-[24px] leading-tight"
          data-testid="live-view-title"
        >
          {datedTitle(title || t("meetings.untitled"), startedAt)}
        </h2>
        <StatusBadge status="recording" />
        <span
          className="mono text-foreground shrink-0 text-[22px] font-semibold tracking-[-0.02em] tabular-nums"
          data-testid="live-view-elapsed"
        >
          {elapsed}
        </span>
      </header>
      <div className="grid min-h-0 flex-1 grid-cols-1 gap-6 @[32rem]:grid-cols-2 @[32rem]:grid-rows-[minmax(0,1fr)]">
        <div className="flex min-h-[16rem] min-w-0 flex-col">
          <LiveTranscriptPanel meetingId={meetingId} />
        </div>
        <Card className="min-h-[18rem] min-w-0 px-4">
          <LiveChatPanel meetingId={meetingId} />
        </Card>
      </div>
    </div>
  );
}
