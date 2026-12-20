import type { MeetingListItem } from "@openstyle/validations";
import { PageHeader, PageShell } from "@renderer/components/page-chrome";
import { Button } from "@renderer/components/ui/button";
import { Input } from "@renderer/components/ui/input";
import { Kbd } from "@renderer/components/ui/kbd";
import { LiveEqualizer } from "@renderer/components/ui/live-equalizer";
import { useCopyToClipboard } from "@renderer/hooks/use-copy-to-clipboard";
import { useElapsedClock } from "@renderer/hooks/use-elapsed-clock";
import {
  acceleratorToCombo,
  keyDisplayLabel,
} from "@renderer/hooks/use-hotkey-recorder";
import { getClient } from "@renderer/lib/api";
import { formatClockDuration, formatTimestamp } from "@renderer/lib/format";
import { IS_MAC } from "@renderer/lib/platform";
import {
  configQueryOptions,
  queryKeys,
  settingsQueryOptions,
} from "@renderer/lib/query";
import { formatClock, formatTimeOfDay } from "@renderer/pages/history/helpers";
import { JobBadge, StatusBadge } from "@renderer/pages/meetings/shared";
import { SETTINGS_KEYS } from "@shared/settings-keys";
import type { TrayScheduleState } from "@shared/tray-popover";
import { useQuery } from "@tanstack/react-query";
import {
  ArrowRight,
  AudioLines,
  Calendar,
  Check,
  Copy,
  MessageSquareText,
  Mic,
  Settings,
  Upload,
} from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";

interface RecentDictationItem {
  id: number;
  raw_text: string;
  cleaned_text: string | null;
  created_at: string;
}

interface MeetingStatusSnapshot {
  status: "idle" | "recording" | "finalizing";
  meetingId: string | null;
  startedAt: number | null;
  pausedAt: number | null;
}

function formatHotkeyLabel(accel: string): string {
  const combo = acceleratorToCombo(accel);
  const keys = [...combo.modifiers, ...(combo.key ? [combo.key] : [])];
  return keys
    .map((k) => (k === "Fn" ? "Fn" : keyDisplayLabel(k)))
    .join(IS_MAC ? "" : "+");
}

function RecentDictationCard({
  item,
}: {
  item: RecentDictationItem;
}): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const { copied, copy } = useCopyToClipboard();
  const text = item.cleaned_text ?? item.raw_text;

  return (
    <div className="group border-border bg-card hover:border-foreground/25 flex items-start gap-3 rounded-[10px] border px-4 py-3 transition-colors">
      <div className="min-w-0 flex-1">
        <p className="text-foreground m-0 line-clamp-2 text-[14px] leading-[1.5]">
          {text}
        </p>
        <p className="mono text-muted-foreground mt-1.5 text-[11px] tabular-nums">
          {formatClock(item.created_at, i18n.language)}
        </p>
      </div>
      <Button
        variant="ghost"
        size="icon-xs"
        className="shrink-0 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100"
        onClick={() => void copy(text)}
        aria-label={t("history.copyText")}
        title={t("history.copyText")}
      >
        {copied ? <Check className="text-primary" /> : <Copy />}
      </Button>
    </div>
  );
}

export default function HomePage(): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const navigate = useNavigate();

  const { data: settings } = useQuery(settingsQueryOptions());
  const { data: config } = useQuery(configQueryOptions());
  const meetingsEnabled = config?.flags?.meetings === true;
  const askEnabled =
    meetingsEnabled && settings?.[SETTINGS_KEYS.meetingChatEnabled] === "true";

  const [meetingStatus, setMeetingStatus] = useState<MeetingStatusSnapshot>({
    status: "idle",
    meetingId: null,
    startedAt: null,
    pausedAt: null,
  });
  const [schedule, setSchedule] = useState<TrayScheduleState | null>(null);
  const [startingMeeting, setStartingMeeting] = useState(false);
  const [askDraft, setAskDraft] = useState("");

  useEffect(() => {
    let alive = true;
    const load = async () => {
      try {
        const [status, sched] = await Promise.all([
          window.api?.getMeetingStatus?.(),
          window.api?.getTraySchedule?.(),
        ]);
        if (!alive) return;
        if (status) setMeetingStatus(status);
        if (sched) setSchedule(sched);
      } catch {
        // IPC unavailable in stripped environments.
      }
    };
    void load();
    const offMeeting = window.api?.onMeetingStatusChanged?.(() => {
      void window.api?.getMeetingStatus?.().then((s) => {
        if (alive && s) setMeetingStatus(s);
      });
    });
    const offSched = window.api?.onTrayScheduleChanged?.(() => {
      void window.api?.getTraySchedule?.().then((s) => {
        if (alive && s) setSchedule(s);
      });
    });
    return () => {
      alive = false;
      offMeeting?.();
      offSched?.();
    };
  }, []);

  const { data: meetings = [] } = useQuery({
    queryKey: queryKeys.meetings.list,
    enabled: meetingsEnabled,
    queryFn: async (): Promise<MeetingListItem[]> => {
      const res = await getClient().api.meetings.$get({ query: {} });
      if (!res.ok) return [];
      return (await res.json()).items;
    },
  });

  const { data: recentDictations = [] } = useQuery({
    queryKey: ["home", "recent-dictations"],
    queryFn: async (): Promise<RecentDictationItem[]> => {
      const res = await getClient().api.history.$get({
        query: { limit: 4, orderBy: "-created_at" },
      });
      if (!res.ok) return [];
      return (await res.json()).items;
    },
  });

  const recording = meetingStatus.status === "recording";
  const paused = recording && meetingStatus.pausedAt !== null;
  const elapsed = useElapsedClock(
    recording ? meetingStatus.startedAt : null,
    paused ? meetingStatus.pausedAt : null,
  );

  const hotkey =
    settings?.[SETTINGS_KEYS.hotkey] || window.api?.defaultHotkey || "Fn";
  const hotkeyMode = settings?.[SETTINGS_KEYS.hotkeyMode] || "hold";
  const hotkeyText = formatHotkeyLabel(hotkey);

  const upcomingEvent = schedule?.event ?? null;
  const recentMeetings = meetings.slice(0, 5);

  const handleStartMeeting = async (eventId?: string) => {
    if (startingMeeting) return;
    setStartingMeeting(true);
    try {
      if (eventId) await window.api?.linkEventToNextStart?.(eventId);
      const res = await window.api?.startMeetingRecording?.();
      if (res?.ok && res.id) {
        navigate(`/meetings?meeting=${encodeURIComponent(res.id)}`);
      } else {
        navigate("/meetings");
      }
    } finally {
      setStartingMeeting(false);
    }
  };

  return (
    <PageShell>
      <div className="mx-auto w-full max-w-[1120px]">
        <PageHeader
          title={t("home.title", { defaultValue: "Home" })}
          subtitle={t("home.subtitle", {
            defaultValue:
              "Start a meeting, dictate into any app, or pick up where you left off.",
          })}
        />

        {/* Primary Action Row — 12-column explicit editorial grid */}
        <section
          aria-label={t("home.quickActions", { defaultValue: "Quick actions" })}
          className="mb-8 grid grid-cols-1 gap-4 lg:grid-cols-12"
        >
          {meetingsEnabled && (
            <div className="border-border bg-card flex flex-col justify-between gap-4 rounded-[14px] border p-5 lg:col-span-7">
              <div>
                <div className="mb-2 flex items-center justify-between gap-2">
                  <span className="eyebrow">
                    {t("home.meetingsCard.eyebrow", {
                      defaultValue: "Meeting Mode",
                    })}
                  </span>
                  {recording && <StatusBadge status="recording" />}
                </div>
                {recording ? (
                  <div className="flex items-center gap-3">
                    <LiveEqualizer paused={paused} />
                    <span className="mono text-foreground text-[24px] font-semibold tracking-[-0.02em] tabular-nums">
                      {elapsed}
                    </span>
                  </div>
                ) : (
                  <>
                    <h2 className="display text-foreground m-0 text-[22px] font-medium leading-snug tracking-[-0.02em]">
                      {t("home.meetingsCard.title", {
                        defaultValue: "Record and summarize your next meeting",
                      })}
                    </h2>
                    <p className="text-muted-foreground mt-1 text-[13px] leading-relaxed">
                      {t("home.meetingsCard.desc", {
                        defaultValue:
                          "Captures your microphone and system audio locally on separate channels.",
                      })}
                    </p>
                  </>
                )}

                {!recording && upcomingEvent && (
                  <div className="border-border bg-background/70 mt-3.5 flex flex-wrap items-center justify-between gap-2 rounded-[10px] border px-3.5 py-2.5">
                    <div className="flex min-w-0 items-center gap-2.5">
                      <Calendar className="text-muted-foreground size-4 shrink-0" />
                      <div className="min-w-0">
                        <div className="text-foreground truncate text-[13px] font-medium">
                          {upcomingEvent.title}
                        </div>
                        <div className="mono text-muted-foreground text-[11px] tabular-nums">
                          {formatTimeOfDay(upcomingEvent.start, i18n.language)}{" "}
                          — {formatTimeOfDay(upcomingEvent.end, i18n.language)}
                        </div>
                      </div>
                    </div>
                    <Button
                      variant="outline"
                      size="xs"
                      disabled={startingMeeting}
                      onClick={() => void handleStartMeeting(upcomingEvent.id)}
                    >
                      {t("home.meetingsCard.recordEvent", {
                        defaultValue: "Record event",
                      })}
                    </Button>
                  </div>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-2.5">
                {recording ? (
                  <Button
                    size="default"
                    className="h-10 px-4"
                    onClick={() =>
                      navigate(
                        meetingStatus.meetingId
                          ? `/meetings?meeting=${encodeURIComponent(meetingStatus.meetingId)}`
                          : "/meetings",
                      )
                    }
                  >
                    <AudioLines data-icon="inline-start" />
                    {t("home.meetingsCard.openLive", {
                      defaultValue: "Open active meeting",
                    })}
                  </Button>
                ) : (
                  <Button
                    size="default"
                    className="h-10 px-4"
                    disabled={startingMeeting}
                    onClick={() => void handleStartMeeting()}
                  >
                    <Mic data-icon="inline-start" />
                    {t("meetings.start")}
                  </Button>
                )}
                <Button
                  variant="outline"
                  size="default"
                  className="h-10 px-4"
                  asChild
                >
                  <Link to="/import">
                    <Upload data-icon="inline-start" />
                    {t("shell.nav.import")}
                  </Link>
                </Button>
              </div>
            </div>
          )}

          <div
            className={
              meetingsEnabled
                ? "border-border bg-card flex flex-col justify-between gap-4 rounded-[14px] border p-5 lg:col-span-5"
                : "border-border bg-card flex flex-col justify-between gap-4 rounded-[14px] border p-5 lg:col-span-12"
            }
          >
            <div>
              <span className="eyebrow">
                {t("home.dictationCard.eyebrow", { defaultValue: "Dictation" })}
              </span>
              <h2 className="display text-foreground mt-2 mb-0 text-[22px] font-medium leading-snug tracking-[-0.02em]">
                {t("home.dictationCard.title", {
                  defaultValue: "Dictate into any app",
                })}
              </h2>
              <p className="text-muted-foreground mt-1 text-[13px] leading-relaxed">
                {hotkeyMode === "toggle"
                  ? t("home.dictationCard.pressHint", {
                      defaultValue:
                        "Press your shortcut anywhere to start and stop dictating.",
                    })
                  : t("home.dictationCard.holdHint", {
                      defaultValue:
                        "Hold your shortcut in any text field, speak naturally, and release to paste.",
                    })}
              </p>
              <div className="border-border bg-background/70 mt-3.5 inline-flex items-center gap-2 rounded-[10px] border px-3 py-2 text-[12.5px]">
                <Mic className="text-muted-foreground size-3.5 shrink-0" />
                <span className="text-muted-foreground">
                  {t("home.dictationCard.shortcutLabel", {
                    defaultValue: "Shortcut",
                  })}
                </span>
                <Kbd>{hotkeyText}</Kbd>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <Button variant="outline" size="sm" asChild>
                <Link to="/today">
                  {t("home.dictationCard.openHistory", {
                    defaultValue: "Open dictations",
                  })}
                  <ArrowRight data-icon="inline-end" />
                </Link>
              </Button>
              <Button variant="ghost" size="sm" asChild>
                <Link to="/settings#recording">
                  <Settings data-icon="inline-start" />
                  {t("home.dictationCard.configure", {
                    defaultValue: "Configure",
                  })}
                </Link>
              </Button>
            </div>
          </div>
        </section>

        {/* Main Content Grid — 7 cols Recent Meetings + 5 cols Recent Dictations & Ask */}
        <section className="grid grid-cols-1 gap-8 lg:grid-cols-12">
          {meetingsEnabled && (
            <div className="min-w-0 lg:col-span-7">
              <div className="mb-3 flex items-center justify-between gap-2">
                <span className="eyebrow">
                  {t("home.recentMeetings.title", {
                    defaultValue: "Recent meetings",
                  })}
                </span>
                <Link
                  to="/meetings"
                  className="text-muted-foreground hover:text-foreground inline-flex items-center gap-1 text-[12.5px] font-medium transition-colors"
                >
                  {t("home.viewAll", { defaultValue: "View all" })}
                  <ArrowRight className="size-3.5" />
                </Link>
              </div>

              {recentMeetings.length === 0 ? (
                <div className="border-border bg-card/50 rounded-[10px] border border-dashed px-6 py-10 text-center">
                  <p className="text-muted-foreground m-0 text-[13.5px]">
                    {t("home.recentMeetings.empty", {
                      defaultValue:
                        "No meetings recorded yet. Start a recording or import an audio file.",
                    })}
                  </p>
                </div>
              ) : (
                <div className="flex flex-col gap-2.5">
                  {recentMeetings.map((meeting) => (
                    <button
                      key={meeting.id}
                      type="button"
                      onClick={() =>
                        navigate(
                          `/meetings?meeting=${encodeURIComponent(meeting.id)}`,
                        )
                      }
                      className="border-border bg-card hover:border-foreground/25 flex w-full items-center justify-between gap-3 rounded-[10px] border px-4 py-3.5 text-left transition-colors focus-visible:outline-2 focus-visible:outline-ring"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="text-foreground truncate text-[14.5px] font-medium leading-snug">
                          {meeting.title || t("meetings.untitled")}
                        </div>
                        <div className="mono text-muted-foreground mt-1 text-[11.5px] tabular-nums">
                          {formatTimestamp(meeting.started_at, i18n.language)} ·{" "}
                          {formatClockDuration(meeting.duration_ms)}
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-2">
                        {meeting.job ? (
                          <JobBadge job={meeting.job} />
                        ) : (
                          <StatusBadge
                            status={meeting.display_status ?? meeting.status}
                          />
                        )}
                      </div>
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}

          <div
            className={
              meetingsEnabled
                ? "flex min-w-0 flex-col gap-6 lg:col-span-5"
                : "flex min-w-0 flex-col gap-6 lg:col-span-12"
            }
          >
            <div>
              <div className="mb-3 flex items-center justify-between gap-2">
                <span className="eyebrow">
                  {t("home.recentDictations.title", {
                    defaultValue: "Recent dictations",
                  })}
                </span>
                <Link
                  to="/today"
                  className="text-muted-foreground hover:text-foreground inline-flex items-center gap-1 text-[12.5px] font-medium transition-colors"
                >
                  {t("home.viewAll", { defaultValue: "View all" })}
                  <ArrowRight className="size-3.5" />
                </Link>
              </div>

              {recentDictations.length === 0 ? (
                <div className="border-border bg-card/50 rounded-[10px] border border-dashed px-6 py-8 text-center">
                  <p className="text-muted-foreground m-0 text-[13px]">
                    {t("home.recentDictations.empty", {
                      defaultValue:
                        "Your dictated snippets will show up here as soon as you use your shortcut.",
                    })}
                  </p>
                </div>
              ) : (
                <div className="flex flex-col gap-2.5">
                  {recentDictations.map((item) => (
                    <RecentDictationCard key={item.id} item={item} />
                  ))}
                </div>
              )}
            </div>

            {askEnabled && (
              <div className="border-border bg-card rounded-[14px] border p-4">
                <div className="mb-2 flex items-center gap-2">
                  <MessageSquareText className="text-muted-foreground size-3.5" />
                  <span className="eyebrow">
                    {t("home.askCard.eyebrow", {
                      defaultValue: "Ask your meetings",
                    })}
                  </span>
                </div>
                <form
                  className="flex items-center gap-2"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const q = askDraft.trim();
                    navigate(q ? `/ask?q=${encodeURIComponent(q)}` : "/ask");
                  }}
                >
                  <Input
                    value={askDraft}
                    onChange={(e) => setAskDraft(e.target.value)}
                    placeholder={t("home.askCard.placeholder", {
                      defaultValue: "What did we decide about the launch?",
                    })}
                    className="h-9 flex-1 text-[13px]"
                  />
                  <Button type="submit" size="sm" className="h-9 shrink-0 px-3">
                    {t("shell.nav.ask")}
                  </Button>
                </form>
              </div>
            )}
          </div>
        </section>
      </div>
    </PageShell>
  );
}
