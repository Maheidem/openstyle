import {
  DEFAULT_HISTORY_FILTERS,
  type HistoryFiltersSetting,
  parseHistoryFilters,
} from "@openstyle/validations";
import { DragSpacer } from "@renderer/components/drag-spacer";
import { MissingModelBanner } from "@renderer/components/missing-model-banner";
import { RetiredModelNotice } from "@renderer/components/retired-model-notice";
import { ServerVoiceNotice } from "@renderer/components/server-voice-notice";
import { SetupCards } from "@renderer/components/setup-cards";
import { TutorialDemo } from "@renderer/components/tutorial-demo";
import { Button } from "@renderer/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@renderer/components/ui/dialog";
import { Label } from "@renderer/components/ui/label";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@renderer/components/ui/popover";
import { Switch } from "@renderer/components/ui/switch";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@renderer/components/ui/tooltip";
import { useCopyToClipboard } from "@renderer/hooks/use-copy-to-clipboard";
import { usePersistentJsonState } from "@renderer/hooks/use-persistent-state";
import { useSearchShortcut } from "@renderer/hooks/use-search-shortcut";
import { type ApiClient, type ApiRes, getClient } from "@renderer/lib/api";
import { formatNumber } from "@renderer/lib/format";
import { type DiffSegment, diffWords } from "@renderer/lib/history-diff";
import { LANGUAGES } from "@renderer/lib/languages";
import { SEARCH_SHORTCUT_LABEL } from "@renderer/lib/platform";
import { queryKeys, settingsQueryOptions } from "@renderer/lib/query";
import { cn, ON_DEVICE_PHRASE } from "@renderer/lib/utils";
import {
  keepPreviousData,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import {
  CalendarDays,
  Check,
  ChevronLeft,
  ChevronRight,
  Clock,
  Copy,
  FileDiff,
  FlaskConical,
  GraduationCap,
  PanelRight,
  Search,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useState } from "react";
import { type DateRange, DayPicker, type Locale } from "react-day-picker";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { SETTINGS_KEYS } from "../../../shared/settings-keys";
import { enUS, loadDayPickerLocale } from "./history/day-picker-locale";
import {
  formatClock,
  formatCost,
  formatRangeLabel,
  formatSeconds,
  getDateGroup,
  getLocalDateString,
  parseLocalDate,
  resolveModelLabel,
} from "./history/helpers";
import {
  formatShare,
  type LanguageStatRow,
  languageWpm,
  roundShares,
} from "./history/language-stats";
import { useModelNames } from "./history/use-model-names";
import {
  STATS_WIDTH_MAX,
  STATS_WIDTH_MIN,
  useStatsPanel,
} from "./history/use-stats-panel";
import { useTutorialHero } from "./history/use-tutorial-hero";

type HistoryClient = ApiClient["api"]["history"];
type HistoryEntry = ApiRes<HistoryClient["$get"]>["items"][number];
type Stats = ApiRes<HistoryClient["stats"]["$get"]>;
/** One local day of usage from GET /api/history/daily, feeding the heatmap. */
type DayActivity = ApiRes<HistoryClient["daily"]["$get"]>["days"][number];

const PAGE_SIZE = 20;
// Stable empty list, so the memoized StatsPanel does not re-render.
const EMPTY_DAYS: DayActivity[] = [];

export default function HistoryPage(): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const [page, setPage] = useState(0);
  const [search, setSearch] = useState("");
  // The filter dialog is transient UI, not persisted state.
  const [filtersOpen, setFiltersOpen] = useState(false);

  const { heroReady, heroDismissed, dismissHero, setShowTutorial } =
    useTutorialHero();
  const {
    statsOpen,
    statsWidth,
    openStats,
    closeStats,
    onResizeStart,
    setStatsWidth,
  } = useStatsPanel();

  // ── Persisted filter + view state ──────────────────────────────────────
  // Date range and view toggles are UI-only preferences, so — like each page's
  // active tab — they live in localStorage rather than the server settings
  // store. `usePersistentJsonState` reads them synchronously on mount, so they
  // survive navigation and app restarts with no fetch round-trip. Diff mode and
  // AI-edit visibility are global toggles applied to every entry at once
  // (driven from the filter panel) rather than per-card state.
  const [filters, setFilters] = usePersistentJsonState(
    "history.filters",
    DEFAULT_HISTORY_FILTERS,
    parseHistoryFilters,
  );
  const {
    preset: activePreset,
    customStartDate,
    customEndDate,
    diffMode,
    showAiEdits,
    nerdMode,
  } = filters;

  // Merge a partial change into the persisted filter blob.
  const patchFilters = useCallback(
    (patch: Partial<HistoryFiltersSetting>) =>
      setFilters((prev) => ({ ...prev, ...patch })),
    [setFilters],
  );

  // Presets are gone: the only date filter is an explicit custom range.
  // Legacy persisted presets (today/weekly/monthly) are treated as all-time.
  const hasCustomRange =
    activePreset === "custom" && !!(customStartDate || customEndDate);
  const startDate = hasCustomRange ? customStartDate : "";
  const endDate = hasCustomRange ? customEndDate : "";

  const timeLabel = hasCustomRange
    ? t("history.timeLabelFiltered")
    : t("history.timeLabelAllTime");

  const filterCount = hasCustomRange ? 1 : 0;

  const selectDateRange = useCallback(
    (range: DateRange | undefined): void => {
      patchFilters({
        preset: range ? "custom" : "all-time",
        customStartDate: range?.from ? getLocalDateString(range.from) : "",
        customEndDate: range?.to ? getLocalDateString(range.to) : "",
      });
      setPage(0);
    },
    [patchFilters],
  );

  // Stable setters for the filter panel's view toggles (memoized child).
  const setDiffMode = useCallback(
    (value: boolean) => patchFilters({ diffMode: value }),
    [patchFilters],
  );
  const setShowAiEdits = useCallback(
    (value: boolean) => patchFilters({ showAiEdits: value }),
    [patchFilters],
  );
  const setNerdMode = useCallback(
    (value: boolean) => patchFilters({ nerdMode: value }),
    [patchFilters],
  );

  const queryClient = useQueryClient();

  // The list and the stats use separate queries. Stats depend only on the date
  // range, so a search keystroke or a page change does not refetch them.
  // `placeholderData` keeps the previous results on screen while a new
  // filter/page/search query loads. Without it, every key change blanks the page
  // to the loading spinner.
  const { data: historyData, isLoading: listLoading } = useQuery({
    queryKey: queryKeys.history.list(page, search, startDate, endDate),
    queryFn: async () => {
      const q: Record<string, string> = {
        limit: String(PAGE_SIZE),
        offset: String(page * PAGE_SIZE),
        orderBy: "-created_at",
      };
      if (search) q.search = search;
      if (startDate) q.start_date = startDate;
      if (endDate) q.end_date = endDate;

      const res = await getClient().api.history.$get({ query: q });
      return res.ok
        ? await res.json()
        : { items: [] as HistoryEntry[], total: 0 };
    },
    placeholderData: keepPreviousData,
  });

  const { data: statsData, isLoading: statsLoading } = useQuery({
    queryKey: queryKeys.history.stats(startDate, endDate),
    queryFn: async () => {
      const statsQ: Record<string, string> = {};
      if (startDate) statsQ.start_date = startDate;
      if (endDate) statsQ.end_date = endDate;

      const res = await getClient().api.history.stats.$get({ query: statsQ });
      return res.ok ? await res.json() : null;
    },
    placeholderData: keepPreviousData,
  });

  const loading = listLoading || statsLoading;
  const entries = historyData?.items ?? [];
  const total = historyData?.total ?? 0;
  const stats = statsData ?? null;
  const totalPages = Math.max(1, Math.ceil(total / PAGE_SIZE));

  // `history_paused` lives in the shared settings map — read it from the same
  // cached ["settings-all"] query the settings pages use instead of a separate
  // single-key round-trip.
  const { data: settings } = useQuery(settingsQueryOptions());
  const modelNames = useModelNames();
  const historyPaused = settings?.[SETTINGS_KEYS.historyPaused] === "true";

  // Per-day usage for the heatmap. Fixed lookback window on the server, so it
  // ignores the list filters; shares the "history" key prefix so a completed
  // transcription invalidates it along with the feed.
  const { data: dailyData } = useQuery({
    queryKey: queryKeys.history.daily,
    queryFn: async () => {
      const res = await getClient().api.history.daily.$get();
      if (!res.ok) return [] as DayActivity[];
      const data = await res.json();
      return data.days;
    },
  });

  // Refetch when the pill reports a completed transcription.
  useEffect(() => {
    const remove = window.api?.onTranscriptionDone(() => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.history.all });
    });
    return () => remove?.();
  }, [queryClient]);

  const searchShortcutEnabled = total > 0 || !!search;
  const searchInputRef = useSearchShortcut(searchShortcutEnabled);

  const invalidate = useCallback(
    () => queryClient.invalidateQueries({ queryKey: queryKeys.history.all }),
    [queryClient],
  );

  const deleteEntry = useCallback(
    async (id: number) => {
      await getClient().api.history[":id"].$delete({
        param: { id: String(id) },
      });
      void invalidate();
    },
    [invalidate],
  );

  // Group entries by day for the feed.
  const groups = useMemo(() => {
    const out: { label: string; items: HistoryEntry[] }[] = [];
    let cur = "";
    for (const e of entries) {
      const label = getDateGroup(e.created_at, lang);
      if (label !== cur) {
        out.push({ label, items: [] });
        cur = label;
      }
      out[out.length - 1].items.push(e);
    }
    return out;
  }, [entries, lang]);

  // Overall speaking speed for the active date range, from the server
  // aggregates (words over spoken-audio minutes).
  const avgWpm =
    stats && stats.total_audio_ms > 0
      ? Math.round(stats.total_words / (stats.total_audio_ms / 60000))
      : 0;

  const daily = dailyData ?? EMPTY_DAYS;

  if (loading) {
    // Keep the real page frame (DragSpacer + scroll column) and show placeholder
    // rows instead of a blank centered spinner, so the panel shows structure
    // immediately while the first /api/history fetch resolves. Matches the main
    // return's wrapper so there's no layout shift when content arrives.
    return (
      <div className="flex h-full min-h-0 flex-col">
        <DragSpacer />
        <div
          className="responsive-page-scroll flex-1 overflow-auto pt-5"
          style={{ scrollbarWidth: "none" } as React.CSSProperties}
        >
          <div className="animate-pulse space-y-3" aria-hidden="true">
            {["s1", "s2", "s3", "s4", "s5", "s6"].map((k) => (
              <div
                key={k}
                className="border-border bg-card h-16 rounded-lg border"
              />
            ))}
          </div>
        </div>
      </div>
    );
  }

  const isGenuineEmpty = stats?.unfiltered_total_sessions === 0;

  const hero = heroReady && !heroDismissed && !isGenuineEmpty && (
    <div className="relative mb-7">
      <button
        type="button"
        onClick={dismissHero}
        aria-label={t("history.dismissHero")}
        title={t("history.dismissHero")}
        className="text-muted-foreground hover:bg-card hover:text-foreground absolute right-3 top-3 z-10 inline-flex h-7 w-7 items-center justify-center rounded-md border border-transparent transition-colors"
      >
        <X className="h-3.5 w-3.5" />
      </button>
      <TutorialDemo />
      <div className="mt-2 flex justify-end">
        <Link
          to="/settings#recording"
          className="text-muted-foreground hover:text-foreground px-2 text-[12px] underline transition-colors"
        >
          {t("history.changeHotkey")}
        </Link>
      </div>
    </div>
  );

  const searchRow = (
    <div className="mb-6 flex gap-2">
      <div className="border-border bg-card flex flex-1 items-center gap-2 rounded-full border px-3.5 py-2">
        <Search className="text-muted-foreground h-3.5 w-3.5 shrink-0" />
        <input
          ref={searchInputRef}
          type="text"
          value={search}
          onChange={(e) => {
            setSearch(e.target.value);
            setPage(0);
          }}
          placeholder={
            total === 1
              ? t("history.searchSingular", { total })
              : t("history.searchPlural", { total })
          }
          className="placeholder:text-muted-foreground/80 text-foreground flex-1 bg-transparent text-[13px] outline-none"
        />
        <span className="text-muted-foreground text-[10px]">
          {SEARCH_SHORTCUT_LABEL}
        </span>
      </div>
      <Button
        variant="outline"
        size="sm"
        onClick={() => setFiltersOpen(true)}
        className={cn(
          "self-center",
          filterCount > 0
            ? "border-foreground/25 text-foreground"
            : "text-muted-foreground",
        )}
      >
        {t("history.filtersBtn")}
      </Button>
      {!statsOpen && (
        <Button
          variant="ghost"
          size="icon-sm"
          className="self-center"
          onClick={openStats}
          aria-label={t("history.openStats")}
          title={t("history.openStats")}
        >
          <PanelRight />
        </Button>
      )}
    </div>
  );

  const feed =
    entries.length === 0 ? (
      <NoSearchResults
        hasSearch={!!search}
        hasDates={hasCustomRange}
        onClear={() => {
          setSearch("");
          patchFilters({
            preset: "all-time",
            customStartDate: "",
            customEndDate: "",
          });
          setPage(0);
        }}
      />
    ) : (
      groups.map((group) =>
        group.items.length === 0 ? null : (
          <FeedGroup
            key={group.label}
            label={
              group.label === "Today"
                ? t("history.groupToday")
                : group.label === "Yesterday"
                  ? t("history.groupYesterday")
                  : group.label
            }
          >
            {group.items.map((entry) => (
              <FeedItem
                key={entry.id}
                entry={entry}
                onDelete={deleteEntry}
                diffMode={diffMode}
                showAiEdits={showAiEdits}
                nerdMode={nerdMode}
                modelNames={modelNames}
              />
            ))}
          </FeedGroup>
        ),
      )
    );

  const pagination = total > PAGE_SIZE && (
    <div className="border-border mt-4 flex items-center justify-between border-t pt-4">
      <span className="text-muted-foreground text-[11px]">
        {total}{" "}
        {total === 1
          ? t("history.sessionSingular")
          : t("history.sessionPlural")}
      </span>
      <div className="flex items-center gap-1">
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={() => setPage((p) => Math.max(0, p - 1))}
          disabled={page === 0}
          aria-label={t("history.prevPage")}
        >
          <ChevronLeft />
        </Button>
        <span className="text-muted-foreground px-2 text-[11px]">
          {page + 1} / {totalPages}
        </span>
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={() => setPage((p) => Math.min(totalPages - 1, p + 1))}
          disabled={page >= totalPages - 1}
          aria-label={t("history.nextPage")}
        >
          <ChevronRight />
        </Button>
      </div>
    </div>
  );

  const filtersModal = (
    <FiltersModal
      open={filtersOpen}
      onOpenChange={setFiltersOpen}
      startDate={startDate}
      endDate={endDate}
      diffMode={diffMode}
      showAiEdits={showAiEdits}
      nerdMode={nerdMode}
      showTutorial={heroReady && !heroDismissed}
      onSelectRange={selectDateRange}
      onDiffModeChange={setDiffMode}
      onShowAiEditsChange={setShowAiEdits}
      onNerdModeChange={setNerdMode}
      onShowTutorialChange={setShowTutorial}
    />
  );

  if (isGenuineEmpty) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        <DragSpacer />
        <div
          className="responsive-page-scroll flex-1 overflow-auto pt-5"
          style={{ scrollbarWidth: "none" } as React.CSSProperties}
        >
          <TranscriptionsPageHeader />
          {historyPaused && <HistoryPausedNotice />}
          <ServerVoiceNotice />
          <RetiredModelNotice />
          <SetupCards />
          <MissingModelBanner tasks={["dictation", "cleanup"]} />
          {hero}
          <EmptyState />
        </div>
      </div>
    );
  }

  // Split layout: a scrollable feed column beside the collapsible, resizable
  // stats panel. The DragSpacer stays at the top; the feed column owns its own
  // scroll so the panel never scrolls out of view.
  return (
    <div className="flex h-full min-h-0 flex-col">
      <DragSpacer />
      <div
        className="grid min-h-0 flex-1"
        style={{
          gridTemplateColumns: statsOpen
            ? `minmax(0,1fr) ${statsWidth}px`
            : "minmax(0,1fr)",
        }}
      >
        <div
          className="responsive-page-scroll min-w-0 overflow-auto pt-5"
          style={
            {
              scrollbarWidth: "none",
              paddingRight: statsOpen ? "1.25rem" : undefined,
            } as React.CSSProperties
          }
        >
          <TranscriptionsPageHeader />
          {historyPaused && <HistoryPausedNotice />}
          <ServerVoiceNotice />
          <RetiredModelNotice />
          <SetupCards />
          <MissingModelBanner tasks={["dictation", "cleanup"]} />
          {hero}
          {searchRow}
          {feed}
          {pagination}
        </div>
        {statsOpen && (
          <StatsPanel
            stats={stats}
            timeLabel={timeLabel}
            daily={daily}
            avgWpm={avgWpm}
            width={statsWidth}
            onClose={closeStats}
            onResizeStart={onResizeStart}
            onWidthChange={setStatsWidth}
          />
        )}
      </div>
      {filtersModal}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Subcomponents
// ---------------------------------------------------------------------------

/**
 * The right-hand stats panel: collapsible via its header button and resizable
 * by dragging its left edge. Memoized so it doesn't re-render on unrelated
 * page state (search typing, pagination).
 */
const StatsPanel = memo(function StatsPanel({
  stats,
  timeLabel,
  daily,
  avgWpm,
  width,
  onClose,
  onResizeStart,
  onWidthChange,
}: {
  stats: Stats | null;
  timeLabel: string;
  daily: DayActivity[];
  avgWpm: number;
  width: number;
  onClose: () => void;
  onResizeStart: (e: React.PointerEvent<HTMLDivElement>) => void;
  onWidthChange: (width: number) => void;
}): React.JSX.Element {
  const { t } = useTranslation();
  return (
    // Fills the full height of its grid cell and stays fixed while the feed
    // column scrolls independently beside it.
    <div className="border-border relative min-h-0 border-l">
      {/* Invisible drag handle straddling the panel's left border. Focusable
          window-splitter: arrow keys nudge the width for keyboard users. */}
      {/* biome-ignore lint/a11y/useSemanticElements: an <hr> can't act as a focusable, draggable window splitter */}
      <div
        role="separator"
        tabIndex={0}
        aria-orientation="vertical"
        aria-label={t("history.resizeStats")}
        aria-valuenow={width}
        aria-valuemin={STATS_WIDTH_MIN}
        aria-valuemax={STATS_WIDTH_MAX}
        onPointerDown={onResizeStart}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") {
            e.preventDefault();
            onWidthChange(width + 16);
          } else if (e.key === "ArrowRight") {
            e.preventDefault();
            onWidthChange(width - 16);
          }
        }}
        className="hover:bg-primary/25 active:bg-primary/40 focus-visible:bg-primary/25 absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize transition-colors outline-none"
      />
      <aside className="flex h-full min-h-0 flex-col overflow-hidden px-4 py-4">
        <div className="-mr-1.5 flex justify-end">
          <Button
            variant="ghost"
            size="icon-xs"
            onClick={onClose}
            aria-label={t("history.closeStats")}
            title={t("history.closeStats")}
          >
            <PanelRight />
          </Button>
        </div>
        <StatsTab
          stats={stats}
          timeLabel={timeLabel}
          daily={daily}
          avgWpm={avgWpm}
        />
      </aside>
    </div>
  );
});

/** Date-range + view options, presented as a modal dialog. */
const FiltersModal = memo(function FiltersModal({
  open,
  onOpenChange,
  startDate,
  endDate,
  diffMode,
  showAiEdits,
  nerdMode,
  showTutorial,
  onSelectRange,
  onDiffModeChange,
  onShowAiEditsChange,
  onNerdModeChange,
  onShowTutorialChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  startDate: string;
  endDate: string;
  diffMode: boolean;
  showAiEdits: boolean;
  nerdMode: boolean;
  showTutorial: boolean;
  onSelectRange: (range: DateRange | undefined) => void;
  onDiffModeChange: (value: boolean) => void;
  onShowAiEditsChange: (value: boolean) => void;
  onNerdModeChange: (value: boolean) => void;
  onShowTutorialChange: (value: boolean) => void;
}): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  // English shows until the locale chunk of the app language loads.
  // The chunk loads when the Filters dialog opens, not when History mounts.
  const [dayPickerLocale, setDayPickerLocale] = useState<Locale>(enUS);
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    loadDayPickerLocale(lang)
      .then((locale) => {
        if (!cancelled) setDayPickerLocale(locale);
      })
      .catch(() => {
        if (!cancelled) setDayPickerLocale(enUS);
      });
    return () => {
      cancelled = true;
    };
  }, [lang, open]);
  const selectedDateRange: DateRange = {
    from: parseLocalDate(startDate),
    to: parseLocalDate(endDate),
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-[400px]">
        <DialogHeader>
          <DialogTitle>{t("history.filterTitle")}</DialogTitle>
        </DialogHeader>

        <div className="flex flex-col gap-5">
          {/* Date range */}
          <div className="flex flex-col gap-2.5">
            <div className="flex items-center justify-between">
              <Label className="text-muted-foreground text-[12px]">
                {t("history.dateRangeLabel")}
              </Label>
              {(startDate || endDate) && (
                <Button
                  variant="link"
                  size="xs"
                  className="text-muted-foreground hover:text-foreground h-auto p-0 text-[11px] underline"
                  onClick={() => onSelectRange(undefined)}
                >
                  {t("history.clearDates")}
                </Button>
              )}
            </div>
            <Popover>
              <PopoverTrigger asChild>
                <Button
                  variant="outline"
                  className="h-9 w-full justify-start gap-2 px-3 text-left text-[13px] font-medium"
                >
                  <CalendarDays data-icon="inline-start" />
                  <span className="truncate">
                    {formatRangeLabel(
                      startDate,
                      endDate,
                      t("history.selectDate"),
                      lang,
                    )}
                  </span>
                </Button>
              </PopoverTrigger>
              <PopoverContent
                align="start"
                className="w-[320px] overflow-visible p-2"
                collisionPadding={8}
                sideOffset={6}
              >
                <DayPicker
                  mode="range"
                  locale={dayPickerLocale}
                  numberOfMonths={2}
                  selected={selectedDateRange}
                  onSelect={onSelectRange}
                  defaultMonth={selectedDateRange.from ?? selectedDateRange.to}
                  classNames={{
                    root: "p-0",
                    months: "flex gap-3",
                    month: "flex flex-col gap-2",
                    month_caption: "flex h-6 items-center justify-center",
                    caption_label: "text-[12px] font-medium text-foreground",
                    nav: "absolute inset-x-2 top-2 flex items-center justify-between",
                    button_previous:
                      "inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground disabled:pointer-events-none disabled:opacity-40",
                    button_next:
                      "inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground disabled:pointer-events-none disabled:opacity-40",
                    chevron: "size-3.5 fill-current",
                    month_grid: "w-full border-collapse border-spacing-0",
                    weekdays: "flex",
                    weekday:
                      "text-muted-foreground flex size-5 items-center justify-center text-[9px] font-normal",
                    week: "flex w-full",
                    day: "relative flex size-5 items-center justify-center p-0 text-center text-[10px]",
                    day_button:
                      "relative z-10 inline-flex size-5 items-center justify-center rounded transition-colors hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                    outside: "text-muted-foreground/45",
                    today:
                      "after:bg-primary after:absolute after:bottom-1 after:left-1/2 after:z-20 after:size-1 after:-translate-x-1/2 after:rounded-full",
                    selected:
                      "text-primary-foreground after:!hidden [&>button]:bg-primary [&>button]:text-primary-foreground [&>button]:hover:bg-primary",
                    range_start:
                      "bg-primary/15 rounded-l-md [&>button]:rounded-l [&>button]:rounded-r-none",
                    range_middle:
                      "bg-primary/15 [&>button]:rounded-none [&>button]:!bg-transparent [&>button]:!text-foreground [&>button]:hover:!bg-transparent",
                    range_end:
                      "bg-primary/15 rounded-r-md [&>button]:rounded-r [&>button]:rounded-l-none",
                  }}
                />
              </PopoverContent>
            </Popover>
          </div>

          {/* View — global toggles that apply to every entry at once */}
          <div className="flex flex-col gap-2.5">
            <span className="text-muted-foreground text-[10px]">
              {t("history.viewLabel")}
            </span>
            <div className="border-border bg-card flex flex-col divide-y divide-border rounded-lg border">
              <ViewToggleRow
                icon={
                  <FileDiff className="text-muted-foreground h-3.5 w-3.5" />
                }
                title={t("history.diffToggle")}
                description={t("history.diffToggleDesc")}
                checked={diffMode}
                onCheckedChange={onDiffModeChange}
              />
              <ViewToggleRow
                icon={
                  <Sparkles className="text-muted-foreground h-3.5 w-3.5" />
                }
                title={t("history.aiEditToggle")}
                description={t("history.aiEditToggleDesc")}
                checked={showAiEdits}
                // Diff mode already shows both raw and cleaned, so the plain
                // AI-edit toggle is moot while diff mode is on.
                disabled={diffMode}
                onCheckedChange={onShowAiEditsChange}
              />
              <ViewToggleRow
                icon={
                  <FlaskConical className="text-muted-foreground h-3.5 w-3.5" />
                }
                title={t("history.nerdToggle")}
                description={t("history.nerdToggleDesc")}
                checked={nerdMode}
                onCheckedChange={onNerdModeChange}
              />
              <ViewToggleRow
                icon={
                  <GraduationCap className="text-muted-foreground h-3.5 w-3.5" />
                }
                title={t("history.tutorialToggle")}
                description={t("history.tutorialToggleDesc")}
                checked={showTutorial}
                onCheckedChange={onShowTutorialChange}
              />
            </div>
          </div>
        </div>

        <DialogFooter>
          <Button onClick={() => onOpenChange(false)}>
            {t("history.done")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
});

/** Aggregate stats + visualisations for the active date range. */
function StatsTab({
  stats,
  timeLabel,
  daily,
  avgWpm,
}: {
  stats: Stats | null;
  timeLabel: string;
  daily: DayActivity[];
  avgWpm: number;
}): React.JSX.Element {
  const { t } = useTranslation();
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-7 overflow-auto pt-4 pr-1">
      {/* Headline numbers — cards in a 2-up grid under an explicit section header */}
      <div className="flex flex-col gap-2.5">
        <div className="flex items-baseline justify-between gap-2">
          <RailLabel>
            {t("today.statsHeading", { defaultValue: "Dictation stats" })}
          </RailLabel>
          <span className="text-muted-foreground/80 text-[10.5px]">
            {timeLabel}
          </span>
        </div>
        <div className="grid grid-cols-2 gap-2.5">
          <HeadlineStat
            n={formatNumber(avgWpm)}
            l={t("today.wpmLabel")}
            sub={t("today.wpmHint", {
              defaultValue: "Average speaking pace vs ~40 wpm typing",
            })}
          />
          <StatCard
            n={formatNumber(stats?.total_words ?? 0)}
            l={t("today.wordsLabel")}
          />
          <StatCard
            n={formatNumber(stats?.total_fixes ?? 0)}
            l={t("today.fixesLabel")}
          />
        </div>
      </div>

      {/* Words share and speed per language (issue #443). An older remote
          server sends no by_language: then the section is not shown. */}
      {stats && stats.total_sessions > 0 && stats.by_language?.length > 0 && (
        <ByLanguage rows={stats.by_language} timeLabel={timeLabel} />
      )}

      {/* Daily usage heatmap */}
      <div className="mb-6 flex flex-col gap-2.5">
        <RailLabel>{t("today.dailyActivity")}</RailLabel>
        <DailyHeatmap data={daily} />
      </div>
    </div>
  );
}

/** The "By language" list: speed and words share of each language. */
function ByLanguage({
  rows,
  timeLabel,
}: {
  rows: LanguageStatRow[];
  timeLabel: string;
}): React.JSX.Element {
  const { t } = useTranslation();
  const shares = roundShares(rows.map((r) => r.words));
  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex items-baseline justify-between gap-2">
        <RailLabel>{t("today.byLanguage")}</RailLabel>
        <span className="text-muted-foreground/70 text-[9.5px]">
          {timeLabel}
        </span>
      </div>
      <div className="border-border bg-card flex flex-col gap-1 rounded-lg border px-1.5 py-1.5">
        {rows.map((row, i) => (
          <LanguageRow
            key={row.language ?? "unknown"}
            row={row}
            share={formatShare(shares[i] ?? 0, row.words)}
            percent={shares[i] ?? 0}
          />
        ))}
      </div>
    </div>
  );
}

function LanguageRow({
  row,
  share,
  percent,
}: {
  row: LanguageStatRow;
  share: string;
  percent: number;
}): React.JSX.Element {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const known = row.language !== null && row.language !== "mixed";
  const name =
    row.language === null
      ? t("today.languageUnknown")
      : row.language === "mixed"
        ? t("today.languageMixed")
        : t(`settings.recording.transcriptionLanguages.${row.language}`, {
            defaultValue:
              LANGUAGES.find((l) => l.id === row.language)?.label ??
              row.language.toUpperCase(),
          });
  const wpm = languageWpm(row);
  // A share above 0 always shows a sliver of the bar.
  const fill = row.words > 0 ? Math.max(percent, 1) : 0;
  return (
    <Tooltip open={open} onOpenChange={setOpen}>
      <TooltipTrigger asChild>
        <button
          type="button"
          onClick={() => setOpen(true)}
          className="hover:bg-muted/50 flex w-full min-w-0 cursor-default flex-col gap-1.5 rounded-md px-2 py-1.5 text-left"
        >
          <span className="flex w-full min-w-0 items-baseline justify-between gap-2">
            <span
              className={cn(
                "truncate text-[11.5px]",
                known ? "text-foreground" : "text-muted-foreground",
              )}
            >
              {name}
            </span>
            <span className="text-muted-foreground shrink-0 text-[10px] tabular-nums">
              {wpm === null ? "—" : t("today.languageWpm", { wpm })}
            </span>
          </span>
          <span className="flex w-full items-center gap-2">
            <span className="bg-muted h-1.5 min-w-0 flex-1 overflow-hidden rounded-full">
              <span
                className={cn(
                  "block h-full rounded-full",
                  known ? "bg-ring" : "bg-muted-foreground/40",
                )}
                style={{ width: `${fill}%` }}
              />
            </span>
            <span className="mono text-muted-foreground w-8 shrink-0 text-right text-[11px] tabular-nums">
              {share}
            </span>
          </span>
        </button>
      </TooltipTrigger>
      <TooltipContent>
        {t("today.languageTooltip", {
          dictations: formatNumber(row.dictations),
          words: formatNumber(row.words),
          minutes: formatNumber(Math.round(row.audio_ms / 60000)),
        })}
      </TooltipContent>
    </Tooltip>
  );
}

function RailLabel({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  return <div className="eyebrow">{children}</div>;
}

/** The wide headline card: number and label on one row, then the time range. */
function HeadlineStat({
  n,
  l,
  sub,
}: {
  n: string;
  l: string;
  // Secondary label rendered below (the time range).
  sub?: string;
}): React.JSX.Element {
  return (
    <div className="border-border bg-card col-span-2 rounded-[10px] border px-4 py-3.5">
      <div className="flex items-baseline gap-2">
        <span className="display text-foreground text-[28px] leading-none tabular-nums">
          {n}
        </span>
        <span className="text-muted-foreground text-[12px]">{l}</span>
      </div>
      {sub && (
        <div className="text-muted-foreground mt-1.5 text-[11.5px] leading-snug">
          {sub}
        </div>
      )}
    </div>
  );
}

/** A bordered stat card matching the filter panel's card styling. */
function StatCard({ n, l }: { n: string; l: string }): React.JSX.Element {
  return (
    <div className="border-border bg-card rounded-[10px] border px-4 py-3.5">
      <div className="display text-foreground text-[26px] leading-none tabular-nums">
        {n}
      </div>
      <div className="text-muted-foreground mt-2 text-[12px] leading-tight">
        {l}
      </div>
    </div>
  );
}

// Heatmap geometry: GitHub-style week columns, Sunday-start, newest week last.
const HEATMAP_WEEKS = 16;
const HEATMAP_CELL = 11;
const HEATMAP_GAP = 2;
const HEATMAP_PITCH = HEATMAP_CELL + HEATMAP_GAP;
// Word-count intensity steps, low → high, on the olive primary.
const HEATMAP_OPACITIES = [0.25, 0.5, 0.75, 1];

/** GitHub-commit-style heatmap of words dictated per local day. */
function DailyHeatmap({ data }: { data: DayActivity[] }): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;

  const byDay = useMemo(
    () => new Map(data.map((d) => [d.day, d.words])),
    [data],
  );
  const max = Math.max(1, ...data.map((d) => d.words));

  const leftPad = 22; // weekday labels
  const topPad = 14; // month labels
  const width = leftPad + HEATMAP_WEEKS * HEATMAP_PITCH - HEATMAP_GAP;
  const height = topPad + 7 * HEATMAP_PITCH - HEATMAP_GAP;

  // First cell = Sunday of the week (HEATMAP_WEEKS - 1) weeks before this one.
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const gridStart = new Date(today);
  gridStart.setDate(
    gridStart.getDate() - gridStart.getDay() - (HEATMAP_WEEKS - 1) * 7,
  );

  const cells: React.JSX.Element[] = [];
  const monthLabels: { x: number; label: string }[] = [];
  let prevMonth = -1;
  for (let w = 0; w < HEATMAP_WEEKS; w++) {
    const weekStart = new Date(gridStart);
    weekStart.setDate(gridStart.getDate() + w * 7);
    if (weekStart.getMonth() !== prevMonth) {
      // Drop the previous label when a month boundary lands within two
      // columns of it, so short leading months don't collide.
      const x = leftPad + w * HEATMAP_PITCH;
      const last = monthLabels[monthLabels.length - 1];
      if (last && x - last.x < 3 * HEATMAP_PITCH) monthLabels.pop();
      monthLabels.push({
        x,
        label: weekStart.toLocaleDateString(lang, { month: "short" }),
      });
      prevMonth = weekStart.getMonth();
    }
    for (let d = 0; d < 7; d++) {
      const date = new Date(gridStart);
      date.setDate(gridStart.getDate() + w * 7 + d);
      if (date > today) continue;
      const words = byDay.get(getLocalDateString(date)) ?? 0;
      const level = words > 0 ? Math.min(4, Math.ceil((words / max) * 4)) : 0;
      cells.push(
        <rect
          key={`${w}-${d}`}
          x={leftPad + w * HEATMAP_PITCH}
          y={topPad + d * HEATMAP_PITCH}
          width={HEATMAP_CELL}
          height={HEATMAP_CELL}
          rx={2}
          fill={level > 0 ? "var(--primary)" : "var(--border)"}
          fillOpacity={level > 0 ? HEATMAP_OPACITIES[level - 1] : 0.4}
        >
          <title>
            {`${t("today.heatmapWords", { count: words })} · ${date.toLocaleDateString(lang, { month: "short", day: "numeric" })}`}
          </title>
        </rect>,
      );
    }
  }

  // Mon / Wed / Fri row labels, from real dates so they localize.
  const weekdayLabels = [1, 3, 5].map((d) => {
    const date = new Date(gridStart);
    date.setDate(gridStart.getDate() + d);
    return {
      y: topPad + d * HEATMAP_PITCH + HEATMAP_CELL - 3,
      label: date.toLocaleDateString(lang, { weekday: "narrow" }),
    };
  });

  return (
    <div className="flex flex-col gap-2">
      <svg
        viewBox={`0 0 ${width} ${height}`}
        width="100%"
        role="img"
        aria-label={t("today.dailyActivity")}
        className="block h-auto"
      >
        {monthLabels.map((m) => (
          <text
            key={m.x}
            x={m.x}
            y={9}
            fontSize={8}
            fill="var(--muted-foreground)"
          >
            {m.label}
          </text>
        ))}
        {weekdayLabels.map((wd) => (
          <text
            key={wd.y}
            x={0}
            y={wd.y}
            fontSize={8}
            fill="var(--muted-foreground)"
          >
            {wd.label}
          </text>
        ))}
        {cells}
      </svg>
      <div className="text-muted-foreground flex items-center justify-end gap-1 text-[9px]">
        <span className="mr-0.5">{t("today.heatmapLess")}</span>
        <span
          className="size-[9px] rounded-[2px]"
          style={{ background: "var(--border)", opacity: 0.4 }}
        />
        {HEATMAP_OPACITIES.map((o) => (
          <span
            key={o}
            className="size-[9px] rounded-[2px]"
            style={{ background: "var(--primary)", opacity: o }}
          />
        ))}
        <span className="ml-0.5">{t("today.heatmapMore")}</span>
      </div>
    </div>
  );
}

function ViewToggleRow({
  icon,
  title,
  description,
  checked,
  disabled,
  onCheckedChange,
}: {
  icon: React.ReactNode;
  title: string;
  description: string;
  checked: boolean;
  disabled?: boolean;
  onCheckedChange: (value: boolean) => void;
}): React.JSX.Element {
  return (
    <div
      className={cn(
        "flex items-center gap-2.5 px-3 py-2.5",
        disabled && "opacity-50",
      )}
    >
      {icon}
      <div className="min-w-0 flex-1">
        <div className="text-foreground text-[12px] font-medium">{title}</div>
        <div className="text-muted-foreground text-[10.5px] leading-snug">
          {description}
        </div>
      </div>
      <Switch
        size="sm"
        checked={checked}
        disabled={disabled}
        onCheckedChange={onCheckedChange}
        aria-label={title}
      />
    </div>
  );
}

function FeedGroup({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className="mb-8">
      <div className="mb-3 flex items-center gap-3">
        <div className="eyebrow">{label}</div>
      </div>
      <div className="flex flex-col gap-3">{children}</div>
    </div>
  );
}

const FeedItem = memo(function FeedItem({
  entry,
  onDelete,
  diffMode,
  showAiEdits,
  nerdMode,
  modelNames,
}: {
  entry: HistoryEntry;
  onDelete: (id: number) => void;
  // Global view toggles driven from the filter panel.
  diffMode: boolean;
  showAiEdits: boolean;
  nerdMode: boolean;
  /** Model id to model name (useModelNames). */
  modelNames: ReadonlyMap<string, string>;
}): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const { copied, copy } = useCopyToClipboard();
  const hasAiEdit =
    !!entry.cleaned_text && entry.cleaned_text.trim() !== entry.raw_text.trim();
  const showDiff = diffMode && hasAiEdit;
  const showCleaned = showAiEdits && hasAiEdit;
  const text =
    showCleaned && entry.cleaned_text ? entry.cleaned_text : entry.raw_text;
  const diff = useMemo(
    () =>
      showDiff && entry.cleaned_text
        ? diffWords(entry.raw_text, entry.cleaned_text)
        : null,
    [showDiff, entry.raw_text, entry.cleaned_text],
  );
  const voice =
    resolveModelLabel(entry.voice_model, modelNames) || entry.voice_provider;
  const llm = resolveModelLabel(entry.llm_model, modelNames);
  // In nerd mode, qualify each model with its provider (STT and post-process),
  // shown right in the header label rather than in a separate line below. The
  // post-process provider is only prefixed when it differs from the STT
  // provider — otherwise it's the same string repeated, so we drop it.
  const voiceLabel =
    nerdMode && entry.voice_provider
      ? `${entry.voice_provider}/${voice}`
      : voice;
  const llmLabel =
    llm &&
    nerdMode &&
    entry.llm_provider &&
    entry.llm_provider !== entry.voice_provider
      ? `${entry.llm_provider}/${llm}`
      : llm;
  const modelLabel = llmLabel ? `${voiceLabel} · ${llmLabel}` : voiceLabel;

  // "Stats for nerds" — surface the data we store but normally hide.
  const wordCount = text.trim() ? text.trim().split(/\s+/).length : 0;
  const wpm =
    entry.audio_duration_ms > 0
      ? Math.round(wordCount / (entry.audio_duration_ms / 60000))
      : null;
  const hasTokens = entry.input_tokens > 0 || entry.output_tokens > 0;

  const copyText = useCallback(() => copy(text), [copy, text]);

  return (
    <div className="group border-border bg-card hover:border-foreground/25 rounded-[10px] border px-4 py-3.5 transition-colors">
      <div className="mb-2 flex items-center gap-2.5">
        <span className="mono text-foreground shrink-0 text-[11.5px] font-medium tabular-nums">
          {formatClock(entry.created_at, i18n.language)}
        </span>
        <span className="bg-muted-foreground/45 h-[3px] w-[3px] shrink-0 rounded-full" />
        <Tooltip>
          <TooltipTrigger asChild>
            <span className="mono border-border/80 bg-secondary text-muted-foreground min-w-0 max-w-fit cursor-default truncate rounded-[5px] border px-2 py-[2px] text-[10px] font-medium tracking-[0.06em] uppercase">
              {modelLabel}
            </span>
          </TooltipTrigger>
          <TooltipContent>{modelLabel}</TooltipContent>
        </Tooltip>
        {entry.cleanup_skipped === "model_missing" && (
          <Tooltip>
            <TooltipTrigger asChild>
              <span
                data-testid="history-cleanup-skipped"
                className="mono shrink-0 cursor-default rounded-[5px] border border-[var(--feedback-warning)]/35 bg-[var(--feedback-warning-tint)] px-2 py-[2px] text-[10px] font-medium tracking-[0.06em] text-[color:var(--feedback-warning)] uppercase"
              >
                {t("history.cleanupSkipped")}
              </span>
            </TooltipTrigger>
            <TooltipContent>{t("history.cleanupSkippedHint")}</TooltipContent>
          </Tooltip>
        )}
        <div className="flex-1" />
        {/* Copy/delete sit before the duration so the actions don't leave a
            reserved blank at the far-right edge when not hovering. */}
        <div className="mr-1 flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100">
          <Button
            variant="ghost"
            size="icon-xs"
            onClick={copyText}
            title={t("history.copyText")}
            aria-label={t("history.copyText")}
          >
            {copied ? <Check className="text-primary" /> : <Copy />}
          </Button>
          <Button
            variant="ghost"
            size="icon-xs"
            onClick={() => onDelete(entry.id)}
            className="hover:text-destructive"
            title={t("history.delete")}
            aria-label={t("history.delete")}
          >
            <Trash2 />
          </Button>
        </div>
        <span className="mono text-muted-foreground shrink-0 text-[11px] tabular-nums">
          {formatSeconds(entry.audio_duration_ms || entry.duration_ms)}
        </span>
        {entry.cost_usd > 0 && (
          <span className="mono text-muted-foreground shrink-0 text-[11px] tabular-nums">
            · {formatCost(entry.cost_usd)}
          </span>
        )}
      </div>
      <p
        className="text-foreground m-0 text-[16.5px] leading-[1.55]"
        style={{ textWrap: "pretty" as never }}
        dir="auto"
      >
        “{diff ? <DiffText segments={diff} /> : text}”
      </p>
      {nerdMode && (
        <div className="mono text-muted-foreground/85 mt-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px]">
          <span>
            {t("history.nerdCompute", {
              label: formatSeconds(entry.duration_ms),
            })}
          </span>
          {wpm !== null && <span>· {t("history.nerdWpm", { n: wpm })}</span>}
          {hasTokens && (
            <span>
              ·{" "}
              {t("history.nerdTok", {
                in: entry.input_tokens,
                out: entry.output_tokens,
              })}
            </span>
          )}
          <span>· {formatCost(entry.cost_usd)}</span>
        </div>
      )}
    </div>
  );
});

/**
 * Inline rendering of a raw→cleaned diff: words the post-processing removed
 * are struck through, words it added are highlighted. Unchanged words render
 * plainly, so both outputs are visible in a single reading pass.
 */
function DiffText({
  segments,
}: {
  segments: DiffSegment[];
}): React.JSX.Element {
  return (
    <>
      {segments.map((seg, idx) => {
        if (seg.type === "same") return seg.text;
        // Keep the segment's trailing whitespace outside the styled span so
        // the strikethrough/background doesn't bleed into the gap after it.
        const content = seg.text.trimEnd();
        const trailing = seg.text.slice(content.length);
        return seg.type === "del" ? (
          <span key={idx}>
            <del className="text-destructive bg-destructive/10 decoration-destructive/60 rounded-[3px]">
              {content}
            </del>
            {trailing}
          </span>
        ) : (
          <span key={idx}>
            <ins className="text-primary bg-primary/10 rounded-[3px] no-underline">
              {content}
            </ins>
            {trailing}
          </span>
        );
      })}
    </>
  );
}

// The title reuses the sidebar label, so both always show the same name.
function TranscriptionsPageHeader(): React.JSX.Element {
  const { t } = useTranslation();
  return (
    <div className="mb-7">
      <h1 className="display text-foreground m-0 text-[32px] font-medium leading-tight tracking-[-0.02em]">
        {t("shell.nav.today")}
      </h1>
      <p className="text-muted-foreground mt-1 max-w-[480px] text-[13px] leading-[1.5]">
        {t("history.subtitle")}
      </p>
    </div>
  );
}

function HistoryPausedNotice(): React.JSX.Element {
  const { t } = useTranslation();
  return (
    <div className="border-[var(--feedback-warning)]/35 bg-[var(--feedback-warning-tint)] text-[color:var(--feedback-warning)] mb-5 flex flex-wrap items-center justify-between gap-3 rounded-lg border px-4 py-3">
      <div className="min-w-0">
        <div className="text-[13px] font-semibold">
          {t("history.pausedTitle")}
        </div>
        <p className="mt-0.5 text-[12px] leading-snug opacity-80">
          {t("history.pausedDesc")}
        </p>
      </div>
      <Button asChild variant="outline" size="sm" className="shrink-0">
        <Link to="/settings#data">{t("history.pausedSettings")}</Link>
      </Button>
    </div>
  );
}

function EmptyState(): React.JSX.Element {
  const { t } = useTranslation();
  return (
    <div className="border-border bg-card mt-4 rounded-[14px] border border-dashed px-9 py-[60px] text-center">
      <div className="bg-accent mx-auto mb-[18px] inline-flex h-16 w-16 items-center justify-center rounded-2xl">
        <Clock className="text-primary h-7 w-7" />
      </div>
      <h2 className="display text-foreground m-0 text-[32px] font-medium leading-none">
        {t("history.emptyTitle")}
      </h2>
      <p className="text-muted-foreground mx-auto mt-2.5 max-w-[440px] text-[14px] leading-[1.55]">
        {t("history.emptyDesc", { phrase: ON_DEVICE_PHRASE })}
      </p>
    </div>
  );
}

function NoSearchResults({
  hasSearch,
  hasDates,
  onClear,
}: {
  hasSearch: boolean;
  hasDates: boolean;
  onClear: () => void;
}): React.JSX.Element {
  const { t } = useTranslation();
  return (
    <div className="border-border bg-card mt-4 rounded-[14px] border border-dashed px-9 py-12 text-center">
      <div className="text-muted-foreground mb-3">
        <span className="display text-[20px]">
          {hasSearch && hasDates
            ? t("history.noResultsBoth")
            : hasSearch
              ? t("history.noResultsSearch")
              : t("history.noResultsDates")}
        </span>
      </div>
      {(hasSearch || hasDates) && (
        <Button
          variant="link"
          onClick={onClear}
          className="h-auto p-0 text-xs font-semibold underline"
        >
          {hasSearch && hasDates
            ? t("history.clearBoth")
            : hasSearch
              ? t("history.clearSearch")
              : t("history.clearFilters")}
        </Button>
      )}
    </div>
  );
}
