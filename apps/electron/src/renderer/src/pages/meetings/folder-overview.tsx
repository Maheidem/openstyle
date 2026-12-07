import {
  type FolderOverview,
  folderOverviewSchema,
  type OverviewActionItem,
  type OverviewItemKind,
  type OverviewSource,
} from "@openstyle/validations";
import { Button } from "@renderer/components/ui/button";
import { getClient } from "@renderer/lib/api";
import { formatClockDuration, formatTimestamp } from "@renderer/lib/format";
import { queryKeys } from "@renderer/lib/query";
import { cn } from "@renderer/lib/utils";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, RefreshCw, Sparkles, X } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  defaultItemsTab,
  ITEMS_PREVIEW_LIMIT,
  type OverviewItemsTab,
  splitActionItems,
  TIMELINE_PREVIEW_LIMIT,
  visibleItems,
  visibleSources,
} from "./folder-overview-model";
import { FolderStandingCard, standingErrorKey } from "./folder-standing";

// The Overview tab of a folder (issue #374, specs/folder-project-page.md).
// Calm hierarchy: Where things stand -> recent Timeline -> compact tabbed
// project notes (Decisions / Open questions / optional Open action items) ->
// People & Tags.

function SourceLinks({
  sources,
  onOpen,
}: {
  sources: readonly OverviewSource[];
  onOpen: (id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const { shown, hidden } = visibleSources(sources, expanded);
  return (
    <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
      {shown.map((s) => (
        <button
          key={s.meeting_id}
          type="button"
          data-testid="overview-source"
          onClick={() => onOpen(s.meeting_id)}
          className="text-muted-foreground hover:text-foreground max-w-[16rem] truncate rounded-sm text-[11px] underline decoration-border underline-offset-2 focus-visible:outline-2 focus-visible:outline-ring"
          title={s.title || t("meetings.untitled")}
        >
          {s.title || t("meetings.untitled")}
          {s.started_at
            ? ` · ${formatTimestamp(s.started_at, i18n.language)}`
            : ""}
        </button>
      ))}
      {hidden > 0 && (
        <button
          type="button"
          onClick={() => setExpanded(true)}
          className="text-muted-foreground hover:text-foreground rounded-sm text-[11px] focus-visible:outline-2 focus-visible:outline-ring"
        >
          {t("meetings.folderOverview.moreSources", { count: hidden })}
        </button>
      )}
    </span>
  );
}

function Section({
  title,
  testId,
  children,
}: {
  title: string;
  testId: string;
  children: React.ReactNode;
}) {
  return (
    <section data-testid={testId} aria-label={title} className="mb-6">
      <h3 className="eyebrow mb-2">{title}</h3>
      {children}
    </section>
  );
}

function Empty({ text }: { text: string }) {
  return (
    <p className="border-border text-muted-foreground rounded-lg border border-dashed px-3.5 py-3 text-[12.5px]">
      {text}
    </p>
  );
}

const card = "border-border bg-card divide-border divide-y rounded-lg border";

function ActionRow({
  item,
  busy,
  onToggle,
  onOpen,
}: {
  item: OverviewActionItem;
  busy: boolean;
  onToggle: (done: boolean) => void;
  onOpen: (id: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <li
      data-testid="overview-action"
      data-done={item.done}
      className="flex min-w-0 items-start gap-2.5 px-3.5 py-2.5"
    >
      <input
        type="checkbox"
        checked={item.done}
        disabled={busy}
        onChange={(event) => onToggle(event.target.checked)}
        aria-label={t(
          item.done
            ? "meetings.folderOverview.markOpen"
            : "meetings.folderOverview.markDone",
          { text: item.text },
        )}
        className="mt-0.5 size-3.5 shrink-0 accent-[var(--accent-passive-ink)]"
      />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <span
          className={cn(
            "text-[12.5px]",
            item.done && "text-muted-foreground line-through",
          )}
        >
          {item.text}
        </span>
        {(item.owner || item.due) && (
          <span className="mono text-muted-foreground text-[10.5px]">
            {[
              item.owner &&
                t("meetings.folderOverview.owner", { name: item.owner }),
              item.due && t("meetings.folderOverview.due", { when: item.due }),
            ]
              .filter(Boolean)
              .join(" · ")}
          </span>
        )}
        <SourceLinks sources={item.sources} onOpen={onOpen} />
      </div>
    </li>
  );
}

function ActionItemsList({
  folderId,
  items,
  expanded,
  onToggleExpand,
  onOpen,
}: {
  folderId: string;
  items: readonly OverviewActionItem[];
  expanded: boolean;
  onToggleExpand: () => void;
  onOpen: (id: string) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [showDone, setShowDone] = useState(false);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const { open, done } = splitActionItems(items);
  const toggle = async (key: string, value: boolean) => {
    setBusyKey(key);
    setFailed(false);
    const queryKey = queryKeys.meetings.folderOverview(folderId);
    queryClient.setQueryData<FolderOverview>(
      queryKey,
      (old) =>
        old && {
          ...old,
          action_items: old.action_items.map((a) =>
            a.key === key ? { ...a, done: value } : a,
          ),
        },
    );
    try {
      const res = await getClient().api.meetings.folders[":id"]["action-items"][
        ":key"
      ].$put({ param: { id: folderId, key }, json: { done: value } });
      if (!res.ok) setFailed(true);
    } catch {
      setFailed(true);
    } finally {
      await queryClient.invalidateQueries({ queryKey });
      setBusyKey(null);
    }
  };
  const allRows = showDone ? [...open, ...done] : open;
  const { shown, hidden } = visibleItems(
    allRows,
    expanded,
    ITEMS_PREVIEW_LIMIT,
  );
  return (
    <div data-testid="overview-actions">
      <p className="text-muted-foreground border-border border-b px-3.5 py-2 text-[11.5px]">
        {t("meetings.folderOverview.actionsHint")}
      </p>
      {shown.length ? (
        <ul className="divide-border divide-y">
          {shown.map((item) => (
            <ActionRow
              key={item.key}
              item={item}
              busy={busyKey === item.key}
              onToggle={(value) => void toggle(item.key, value)}
              onOpen={onOpen}
            />
          ))}
        </ul>
      ) : (
        <p className="text-muted-foreground px-3.5 py-3 text-[12.5px]">
          {t(
            items.length
              ? "meetings.folderOverview.allDone"
              : "meetings.folderOverview.noActions",
          )}
        </p>
      )}
      {failed && (
        <p className="text-destructive px-3.5 pb-2 text-xs" role="alert">
          {t("meetings.folderOverview.markFailed")}
        </p>
      )}
      {(hidden > 0 ||
        (expanded && allRows.length > ITEMS_PREVIEW_LIMIT) ||
        done.length > 0) && (
        <div className="border-border flex flex-wrap items-center gap-3 border-t px-3.5 py-2">
          {(hidden > 0 ||
            (expanded && allRows.length > ITEMS_PREVIEW_LIMIT)) && (
            <button
              type="button"
              data-testid="overview-items-toggle"
              onClick={onToggleExpand}
              className="text-muted-foreground hover:text-foreground rounded-sm text-xs underline decoration-border underline-offset-4 focus-visible:outline-2 focus-visible:outline-ring"
            >
              {expanded
                ? t("meetings.folderOverview.showFewer")
                : t("meetings.folderOverview.showAll", {
                    count: allRows.length,
                  })}
            </button>
          )}
          {done.length > 0 && (
            <button
              type="button"
              data-testid="overview-show-done"
              onClick={() => setShowDone(!showDone)}
              className="text-muted-foreground hover:text-foreground rounded-sm text-xs underline decoration-border underline-offset-4 focus-visible:outline-2 focus-visible:outline-ring"
            >
              {t(
                showDone
                  ? "meetings.folderOverview.hideDone"
                  : "meetings.folderOverview.showDone",
                { count: done.length },
              )}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

function SourcedItemList({
  folderId,
  kind,
  items,
  expanded,
  onToggleExpand,
  onOpen,
  listTestId,
  rowTestId,
  emptyText,
}: {
  folderId: string;
  kind: OverviewItemKind;
  items: FolderOverview["decisions"];
  expanded: boolean;
  onToggleExpand: () => void;
  onOpen: (id: string) => void;
  listTestId: string;
  rowTestId: string;
  emptyText: string;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  const dismiss = async (key: string) => {
    setBusyKey(key);
    setFailed(false);
    const queryKey = queryKeys.meetings.folderOverview(folderId);
    queryClient.setQueryData<FolderOverview>(queryKey, (old) => {
      if (!old) return old;
      return kind === "decision"
        ? { ...old, decisions: old.decisions.filter((d) => d.key !== key) }
        : {
            ...old,
            open_questions: old.open_questions.filter((q) => q.key !== key),
          };
    });
    try {
      const res = await getClient().api.meetings.folders[":id"].items[":kind"][
        ":key"
      ].$put({
        param: { id: folderId, kind, key },
        json: { dismissed: true },
      });
      if (!res.ok) setFailed(true);
    } catch {
      setFailed(true);
    } finally {
      await queryClient.invalidateQueries({ queryKey });
      await queryClient.invalidateQueries({
        queryKey: queryKeys.meetings.folderStanding(folderId),
      });
      setBusyKey(null);
    }
  };

  const { shown, hidden } = visibleItems(items, expanded, ITEMS_PREVIEW_LIMIT);
  const dismissLabel = (text: string) =>
    t(
      kind === "decision"
        ? "meetings.folderOverview.dismissDecision"
        : "meetings.folderOverview.dismissQuestion",
      { text },
    );

  return (
    <div data-testid={listTestId}>
      {shown.length > 0 ? (
        <ul className="divide-border divide-y">
          {shown.map((item) => (
            <li
              key={item.key}
              data-testid={rowTestId}
              className="group flex min-w-0 items-start justify-between gap-2 px-3.5 py-2.5"
            >
              <div className="flex min-w-0 flex-1 flex-col gap-1">
                <span className="text-[12.5px] leading-snug">{item.text}</span>
                <SourceLinks sources={item.sources} onOpen={onOpen} />
              </div>
              <Button
                variant="ghost"
                size="icon-xs"
                data-testid="overview-dismiss-item"
                disabled={busyKey === item.key}
                onClick={() => void dismiss(item.key)}
                aria-label={dismissLabel(item.text)}
                title={dismissLabel(item.text)}
                className="text-muted-foreground hover:text-foreground shrink-0 opacity-75 transition-opacity hover:opacity-100 focus-visible:opacity-100 min-[900px]:opacity-0 min-[900px]:group-hover:opacity-100 min-[900px]:group-focus-within:opacity-100"
              >
                {kind === "question" ? <Check /> : <X />}
              </Button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-muted-foreground px-3.5 py-3 text-[12.5px]">
          {emptyText}
        </p>
      )}
      {failed && (
        <p className="text-destructive px-3.5 pb-2 text-xs" role="alert">
          {t("meetings.folderOverview.dismissFailed")}
        </p>
      )}
      {(hidden > 0 || (expanded && items.length > ITEMS_PREVIEW_LIMIT)) && (
        <div className="border-border border-t px-3.5 py-2">
          <button
            type="button"
            data-testid="overview-items-toggle"
            onClick={onToggleExpand}
            className="text-muted-foreground hover:text-foreground rounded-sm text-xs underline decoration-border underline-offset-4 focus-visible:outline-2 focus-visible:outline-ring"
          >
            {expanded
              ? t("meetings.folderOverview.showFewer")
              : t("meetings.folderOverview.showAll", { count: items.length })}
          </button>
        </div>
      )}
    </div>
  );
}

function ProjectNotesCard({
  folderId,
  overview,
  showActionItems,
  initialTab,
  onOpen,
}: {
  folderId: string;
  overview: FolderOverview;
  showActionItems: boolean;
  initialTab?: OverviewItemsTab;
  onOpen: (id: string) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const openActions = splitActionItems(overview.action_items).open;
  const computedDefault =
    initialTab && (initialTab !== "actions" || showActionItems)
      ? initialTab
      : defaultItemsTab(
          {
            decisions: overview.decisions.length,
            questions: overview.open_questions.length,
            actions: openActions.length,
          },
          showActionItems,
        );
  const [selectedTab, setSelectedTab] = useState<OverviewItemsTab | null>(null);
  const activeTab: OverviewItemsTab =
    selectedTab && (selectedTab !== "actions" || showActionItems)
      ? selectedTab
      : computedDefault;
  const [expanded, setExpanded] = useState(false);
  const [curating, setCurating] = useState(false);
  const [curateError, setCurateError] = useState<string | null>(null);

  const curate = async () => {
    setCurating(true);
    setCurateError(null);
    try {
      const res = await getClient().api.meetings.folders[":id"].standing.$post({
        param: { id: folderId },
      });
      const body: unknown = await res.json();
      if (res.ok) {
        await Promise.all([
          queryClient.invalidateQueries({
            queryKey: queryKeys.meetings.folderOverview(folderId),
          }),
          queryClient.invalidateQueries({
            queryKey: queryKeys.meetings.folderStanding(folderId),
          }),
        ]);
      } else {
        setCurateError(t(standingErrorKey(body)));
      }
    } catch {
      setCurateError(t("meetings.folderOverview.curateFailed"));
    } finally {
      setCurating(false);
    }
  };

  const tabs: { id: OverviewItemsTab; label: string; count: number }[] = [
    {
      id: "decisions",
      label: t("meetings.folderOverview.decisionsTitle"),
      count: overview.decisions.length,
    },
    {
      id: "questions",
      label: t("meetings.folderOverview.questionsTitle"),
      count: overview.open_questions.length,
    },
    ...(showActionItems
      ? [
          {
            id: "actions" as const,
            label: t("meetings.folderOverview.actionsTitle"),
            count: openActions.length,
          },
        ]
      : []),
  ];

  const curated = overview.curated;
  const canCurate =
    overview.decisions.length > 0 ||
    overview.open_questions.length > 0 ||
    openActions.length > 0;

  return (
    <section
      data-testid="overview-items-card"
      aria-label={t("meetings.folderOverview.decisionsTitle")}
      className="border-border bg-card mb-6 overflow-hidden rounded-lg border"
    >
      <div className="border-border flex flex-wrap items-center justify-between gap-2 border-b px-3 py-2">
        <div role="tablist" className="flex flex-wrap items-center gap-1">
          {tabs.map((tab) => {
            const selected = activeTab === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={selected}
                data-testid={`overview-tab-${tab.id}`}
                onClick={() => {
                  setSelectedTab(tab.id);
                  setExpanded(false);
                }}
                className={cn(
                  "flex items-center gap-1.5 rounded-md px-2.5 py-1 text-[12px] font-medium transition-colors focus-visible:outline-2 focus-visible:outline-ring",
                  selected
                    ? "bg-accent text-foreground"
                    : "text-muted-foreground hover:text-foreground hover:bg-accent/40",
                )}
              >
                <span>{tab.label}</span>
                <span className="mono text-[10.5px] opacity-70 tabular-nums">
                  {tab.count}
                </span>
              </button>
            );
          })}
        </div>
        <div className="flex items-center gap-2">
          {curated?.active && !curated.stale ? (
            <span
              data-testid="overview-curated-badge"
              className="text-muted-foreground inline-flex items-center gap-1 rounded-full border border-border px-2 py-0.5 text-[10.5px]"
            >
              <Sparkles className="size-2.5" />
              {t("meetings.folderOverview.curatedBadge")}
            </span>
          ) : (
            canCurate && (
              <>
                {!curated?.active && (
                  <span className="text-muted-foreground text-[11px]">
                    {t("meetings.folderOverview.rawBadge")}
                  </span>
                )}
                <Button
                  variant="ghost"
                  size="xs"
                  data-testid="overview-curate-btn"
                  disabled={curating}
                  onClick={() => void curate()}
                >
                  {curating ? (
                    <RefreshCw className="animate-spin" />
                  ) : (
                    <Sparkles />
                  )}
                  {t(
                    curating
                      ? "meetings.folderOverview.curating"
                      : curated?.active
                        ? "meetings.folderStanding.refresh"
                        : "meetings.folderOverview.curateNow",
                  )}
                </Button>
              </>
            )
          )}
        </div>
      </div>
      {curateError && (
        <p
          className="text-destructive border-border border-b px-3.5 py-2 text-xs"
          role="alert"
        >
          {curateError}
        </p>
      )}
      {activeTab === "decisions" && (
        <SourcedItemList
          folderId={folderId}
          kind="decision"
          items={overview.decisions}
          expanded={expanded}
          onToggleExpand={() => setExpanded(!expanded)}
          onOpen={onOpen}
          listTestId="overview-decisions"
          rowTestId="overview-decision"
          emptyText={t("meetings.folderOverview.noDecisions")}
        />
      )}
      {activeTab === "questions" && (
        <SourcedItemList
          folderId={folderId}
          kind="question"
          items={overview.open_questions}
          expanded={expanded}
          onToggleExpand={() => setExpanded(!expanded)}
          onOpen={onOpen}
          listTestId="overview-questions"
          rowTestId="overview-question"
          emptyText={t("meetings.folderOverview.noQuestions")}
        />
      )}
      {activeTab === "actions" && showActionItems && (
        <ActionItemsList
          folderId={folderId}
          items={overview.action_items}
          expanded={expanded}
          onToggleExpand={() => setExpanded(!expanded)}
          onOpen={onOpen}
        />
      )}
    </section>
  );
}

function Chips({
  items,
  testId,
}: {
  items: { name: string; meeting_count: number }[];
  testId: string;
}) {
  return (
    <ul className="flex flex-wrap gap-1.5" data-testid={testId}>
      {items.map((p) => (
        <li
          key={p.name}
          className="border-border bg-card flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[12px]"
        >
          {p.name}
          <span className="mono text-muted-foreground text-[10.5px] tabular-nums">
            {p.meeting_count}
          </span>
        </li>
      ))}
    </ul>
  );
}

export function FolderOverviewView({
  folderId,
  onOpen,
  showActionItems = true,
  initialTab,
}: {
  folderId: string;
  onOpen: (id: string) => void;
  showActionItems?: boolean;
  initialTab?: OverviewItemsTab;
}) {
  const { t, i18n } = useTranslation();
  const [timelineExpanded, setTimelineExpanded] = useState(false);
  const { data, isError, isPending } = useQuery({
    queryKey: queryKeys.meetings.folderOverview(folderId),
    queryFn: async (): Promise<FolderOverview> => {
      const res = await getClient().api.meetings.folders[":id"].overview.$get({
        param: { id: folderId },
      });
      if (!res.ok) throw new Error("overview_failed");
      return folderOverviewSchema.parse(await res.json());
    },
  });
  if (isPending || isError) {
    return (
      <p
        className="text-muted-foreground py-5 text-xs"
        role={isError ? "alert" : undefined}
      >
        {t(
          isError
            ? "meetings.folderOverview.failed"
            : "meetings.folderOverview.loading",
        )}
      </p>
    );
  }
  const o = data;
  const timeline = visibleItems(
    o.timeline,
    timelineExpanded,
    TIMELINE_PREVIEW_LIMIT,
  );
  return (
    <div data-testid="folder-overview" className="pt-4">
      {o.last_activity && (
        <p className="text-muted-foreground mb-4 text-[11.5px]">
          {t("meetings.folderOverview.lastActivity", {
            date: formatTimestamp(o.last_activity, i18n.language),
          })}
        </p>
      )}
      {o.counts.meetings > 0 && o.counts.summarized === 0 && (
        <p
          data-testid="overview-no-summaries"
          className="border-border bg-card text-muted-foreground mb-5 rounded-lg border px-3.5 py-2.5 text-[12.5px]"
        >
          {t("meetings.folderOverview.noSummaries")}
        </p>
      )}
      <FolderStandingCard folderId={folderId} />
      <Section
        title={t("meetings.folderOverview.timelineTitle")}
        testId="overview-timeline"
      >
        {timeline.shown.length ? (
          <div className={card}>
            <ul className="divide-border divide-y">
              {timeline.shown.map((m) => (
                <li key={m.meeting_id} data-testid="overview-timeline-row">
                  <button
                    type="button"
                    onClick={() => onOpen(m.meeting_id)}
                    className="hover:bg-accent/50 flex w-full min-w-0 flex-col gap-0.5 px-3.5 py-2 text-left transition-colors focus-visible:outline-2 focus-visible:outline-ring"
                  >
                    <div className="flex w-full min-w-0 items-baseline justify-between gap-2">
                      <span className="truncate text-[12.5px] font-medium">
                        {m.title || t("meetings.untitled")}
                      </span>
                      <span className="mono text-muted-foreground shrink-0 text-[10px]">
                        {formatTimestamp(m.started_at, i18n.language)} ·{" "}
                        {formatClockDuration(m.duration_ms)}
                      </span>
                    </div>
                    <span
                      className={cn(
                        "line-clamp-2 text-[12px]",
                        m.gist
                          ? "text-muted-foreground"
                          : "text-muted-foreground italic",
                      )}
                    >
                      {m.gist ?? t("meetings.folderOverview.noGist")}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
            {(timeline.hidden > 0 ||
              (timelineExpanded &&
                o.timeline.length > TIMELINE_PREVIEW_LIMIT)) && (
              <div className="px-3.5 py-2">
                <button
                  type="button"
                  data-testid="overview-timeline-toggle"
                  onClick={() => setTimelineExpanded(!timelineExpanded)}
                  className="text-muted-foreground hover:text-foreground rounded-sm text-xs underline decoration-border underline-offset-4 focus-visible:outline-2 focus-visible:outline-ring"
                >
                  {timelineExpanded
                    ? t("meetings.folderOverview.showFewer")
                    : t("meetings.folderOverview.showAll", {
                        count: o.timeline.length,
                      })}
                </button>
              </div>
            )}
          </div>
        ) : (
          <Empty text={t("meetings.folderOverview.noMeetings")} />
        )}
        {o.counts.meetings > o.timeline.length && (
          <p className="text-muted-foreground mt-2 text-xs">
            {t("meetings.folders.listLimit", {
              count: o.timeline.length,
              total: o.counts.meetings,
            })}
          </p>
        )}
      </Section>
      <ProjectNotesCard
        folderId={folderId}
        overview={o}
        showActionItems={showActionItems}
        initialTab={initialTab}
        onOpen={onOpen}
      />
      <div className="grid grid-cols-1 gap-5 min-[900px]:grid-cols-2">
        <Section
          title={t("meetings.folderOverview.peopleTitle")}
          testId="overview-people"
        >
          {o.people.length ? (
            <Chips items={o.people} testId="overview-people-list" />
          ) : (
            <Empty text={t("meetings.folderOverview.noPeople")} />
          )}
        </Section>
        <Section
          title={t("meetings.folderOverview.tagsTitle")}
          testId="overview-tags"
        >
          {o.tags.length ? (
            <Chips items={o.tags} testId="overview-tags-list" />
          ) : (
            <Empty text={t("meetings.folderOverview.noTags")} />
          )}
        </Section>
      </div>
    </div>
  );
}
