import { getClient } from "@renderer/lib/api";
import { cn } from "@renderer/lib/utils";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";

/** The live panel asks the server for new text about once each second. */
const LIVE_POLL_MS = 1000;

export function formatLiveTime(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

/** The live state of a recording (issue #375). Shared by the two panels. */
export function useLiveTranscript(meetingId: string | null) {
  return useQuery({
    queryKey: ["meetings", "live", meetingId],
    enabled: !!meetingId,
    refetchInterval: LIVE_POLL_MS,
    queryFn: async () => {
      const res = await getClient().api.meetings[":id"].live.$get({
        param: { id: meetingId ?? "" },
      });
      if (!res.ok) throw new Error("Failed to load the live transcript");
      return await res.json();
    },
  });
}

/** The text for the reason that the live transcript is not available. */
function unavailableKey(reason: string | undefined): string {
  switch (reason) {
    case "no_api_key":
      return "meetings.liveChat.unavailableNoKey";
    case "no_model":
      return "meetings.liveChat.unavailableNoModel";
    case "no_provider":
      return "meetings.liveChat.unavailableNoProvider";
    case "model_missing":
      return "meetings.liveChat.unavailableModel";
    case "worker_missing":
      return "meetings.liveChat.unavailableWorker";
    default:
      return "meetings.liveChat.unavailable";
  }
}

/**
 * Live transcript in the left column of the live view. Experimental: the
 * parent shows it only while the setting is on. It shows the final lines and
 * one grey partial line for each channel, and scrolls to the end.
 */
export function LiveTranscriptPanel({
  meetingId,
}: {
  meetingId: string | null;
}): React.JSX.Element {
  const { t } = useTranslation();
  const { data } = useLiveTranscript(meetingId);
  const endRef = useRef<HTMLDivElement>(null);
  const lines = data?.lines ?? [];
  const last = lines[lines.length - 1];
  const scrollKey = `${lines.length}:${last?.text.length ?? 0}`;

  // biome-ignore lint/correctness/useExhaustiveDependencies: scroll on new text
  useEffect(() => {
    endRef.current?.scrollIntoView?.({ block: "nearest" });
  }, [scrollKey]);

  return (
    <section
      className="flex min-h-0 flex-1 flex-col"
      data-testid="live-transcript"
      aria-label={t("meetings.liveChat.transcriptTitle")}
    >
      <div className="mb-3 flex shrink-0 items-center gap-2">
        <span className="eyebrow">
          {t("meetings.liveChat.transcriptTitle")}
        </span>
        <span className="mono text-muted-foreground text-[10.5px] uppercase tracking-[0.08em]">
          {t("meetings.liveChat.experimental")}
        </span>
      </div>
      {data?.status === "unavailable" ? (
        <p
          className="text-muted-foreground text-[13.5px] leading-relaxed"
          data-testid="live-unavailable"
          data-reason={data.reason ?? ""}
        >
          {t(unavailableKey(data.reason))}
        </p>
      ) : (
        <div
          className="min-h-0 flex-1 space-y-2.5 overflow-y-auto pr-2 text-[16px] leading-[1.6]"
          data-testid="live-transcript-scroll"
        >
          {data?.status === "warming" && lines.length === 0 && (
            <p
              className="text-muted-foreground text-[14px]"
              data-testid="live-warming"
            >
              {t("meetings.liveChat.warming")}
            </p>
          )}
          {lines.map((line) => (
            <p
              key={`${line.source}-${line.startMs}-${line.final}`}
              className={cn(
                "rounded-[10px] px-2.5 py-1.5 transition-colors",
                line.final
                  ? "text-foreground"
                  : "bg-[var(--accent-passive-tint)] text-foreground",
              )}
              data-testid={line.final ? "live-line" : "live-partial"}
            >
              <span className="mono text-muted-foreground mr-2 text-[11px] tabular-nums">
                {formatLiveTime(line.startMs)}
              </span>
              <span className="mono text-muted-foreground mr-2 text-[11px] font-semibold uppercase tracking-[0.06em]">
                {line.source === "mic"
                  ? t("meetings.liveChat.sourceMe")
                  : t("meetings.liveChat.sourceThem")}
              </span>
              {line.text}
            </p>
          ))}
          <div ref={endRef} />
        </div>
      )}
    </section>
  );
}
