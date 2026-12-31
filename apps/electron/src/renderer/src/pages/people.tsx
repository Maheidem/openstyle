import { SETTINGS_KEYS } from "@shared/settings-keys";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  BookUser,
  Check,
  CheckCircle2,
  ExternalLink,
  Folder,
  GitMerge,
  Loader2,
  MessageSquareText,
  Mic,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Square,
  Trash2,
  UserCheck,
  Users,
  VolumeX,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { Button } from "../components/ui/button";
import { Input } from "../components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../components/ui/select";
import { Switch } from "../components/ui/switch";
import { Textarea } from "../components/ui/textarea";
import { apiFetch } from "../lib/api";
import { settingsQueryOptions } from "../lib/query";
import { cn } from "../lib/utils";

// ---------------------------------------------------------------------------
// Types (mirroring apps/server/src/lib/meetings/people-insights.ts)
// ---------------------------------------------------------------------------

type VoiceprintStrength = "weak" | "good" | "strong";

interface EnrichedVoiceprint {
  id: string;
  displayName: string;
  aliases: string[];
  isOwner: boolean;
  sampleCount: number;
  totalSpeechMs: number;
  meetingCount: number;
  folderNames: string[];
  strength: VoiceprintStrength;
  hasAudioSample: boolean;
  lastSeenAt: number | null;
  updatedAt: number;
  createdAt: number;
}

interface SimilarPair {
  sourceId: string;
  sourceName: string;
  targetId: string;
  targetName: string;
  similarity: number;
  kind: "likely_duplicate" | "similar_voice";
}

interface PendingSuggestion {
  meetingId: string;
  meetingTitle: string;
  startedAt: number;
  folderName: string | null;
  speakerLabel: string;
  suggestedName: string;
  confidence: number | null;
  source: string | null;
  hasAudio: boolean;
}

interface UnknownAppearance {
  meetingId: string;
  meetingTitle: string;
  startedAt: number;
  folderName: string | null;
  speakerLabel: string;
  speechMs: number;
  hasAudio: boolean;
}

interface RecurringUnknown {
  clusterId: string;
  meetingCount: number;
  totalSpeechMs: number;
  folderNames: string[];
  appearances: UnknownAppearance[];
}

interface PeopleOverview {
  voiceprints: EnrichedVoiceprint[];
  similarPairs: SimilarPair[];
  pendingSuggestions: PendingSuggestion[];
  recurringUnknowns: RecurringUnknown[];
  unindexedMeetingCount: number;
}

interface PersonMeetingEntry {
  id: string;
  title: string;
  startedAt: number;
  durationMs: number;
  folderId: string | null;
  folderName: string | null;
  speakerLabel: string;
  status: "confirmed" | "auto" | "suggested";
  source: string | null;
  confidence: number | null;
  speechMs: number;
  sharePct: number | null;
  hasAudio: boolean;
}

type DossierSection =
  | "expertise"
  | "style"
  | "openLoopsTheirs"
  | "openLoopsYours";

interface PersonDossierCitation {
  meetingId: string;
  title: string;
  startedAt: number;
}

interface PersonDossierItemView {
  id: string;
  text: string;
  citations: PersonDossierCitation[];
}

interface PersonDossierView {
  voiceprintId: string;
  roleSummary: string;
  expertise: PersonDossierItemView[];
  style: PersonDossierItemView[];
  openLoopsTheirs: PersonDossierItemView[];
  openLoopsYours: PersonDossierItemView[];
  userNotes: string;
  meetingCountProcessed: number;
  generatedAt: number | null;
  updatedAt: number;
}

interface PersonDetail {
  id: string;
  displayName: string;
  aliases: string[];
  isOwner: boolean;
  sampleCount: number;
  totalSpeechMs: number;
  strength: VoiceprintStrength;
  hasAudioSample: boolean;
  meetingCount: number;
  confirmedCount: number;
  autoCount: number;
  suggestedCount: number;
  avgSharePct: number | null;
  firstSeenAt: number | null;
  lastSeenAt: number | null;
  updatedAt: number;
  createdAt: number;
  folders: { id: string; name: string; meetingCount: number }[];
  meetings: PersonMeetingEntry[];
  similarPeople: {
    id: string;
    displayName: string;
    similarity: number;
    kind: "likely_duplicate" | "similar_voice";
  }[];
  dossier: PersonDossierView | null;
}

interface LibraryScanStatus {
  status: "idle" | "running" | "done" | "cancelled" | "error";
  phase: "indexing" | "enrolling" | "matching" | null;
  totalMeetings: number;
  processedMeetings: number;
  currentMeetingTitle: string | null;
  indexedMeetings: number;
  enrolledVoiceprints: number;
  autoMatchedSpeakers: number;
  suggestedSpeakers: number;
  error: string | null;
  startedAt: number | null;
  finishedAt: number | null;
}

// ---------------------------------------------------------------------------
// Helpers & API
// ---------------------------------------------------------------------------

const OVERVIEW_KEY = ["people", "overview"] as const;
const DETAIL_KEY = (id: string) => ["people", "detail", id] as const;
const SCAN_KEY = ["people", "scan"] as const;

async function fetchOverview(): Promise<PeopleOverview> {
  const res = await apiFetch("/api/voiceprints/overview");
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as PeopleOverview;
}

async function fetchDetail(id: string): Promise<PersonDetail> {
  const res = await apiFetch(
    `/api/voiceprints/${encodeURIComponent(id)}/detail`,
  );
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as PersonDetail;
}

async function fetchScanStatus(): Promise<LibraryScanStatus> {
  const res = await apiFetch("/api/voiceprints/scan/status");
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as LibraryScanStatus;
}

function formatSpeechDuration(ms: number): string {
  const totalSec = Math.max(0, Math.round(ms / 1000));
  if (totalSec < 60) return `${totalSec}s`;
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  if (mins < 60) return secs > 0 ? `${mins}m ${secs}s` : `${mins}m`;
  const hrs = Math.floor(mins / 60);
  const remMins = mins % 60;
  return remMins > 0 ? `${hrs}h ${remMins}m` : `${hrs}h`;
}

function formatDate(ts: number | null): string {
  if (!ts) return "—";
  try {
    return new Intl.DateTimeFormat(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
    }).format(new Date(ts));
  } catch {
    return "—";
  }
}

function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return "?";
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return `${parts[0][0] ?? ""}${parts[parts.length - 1][0] ?? ""}`.toUpperCase();
}

function strengthMeta(
  s: VoiceprintStrength,
  t: (key: string) => string,
): {
  label: string;
  dotClass: string;
  badgeClass: string;
} {
  if (s === "strong") {
    return {
      label: t("people.strength.strong"),
      dotClass: "bg-[var(--feedback-success)]",
      badgeClass:
        "bg-[var(--feedback-success-tint)] text-[color:var(--feedback-success)] border-[var(--feedback-success)]/25",
    };
  }
  if (s === "good") {
    return {
      label: t("people.strength.good"),
      dotClass: "bg-ring",
      badgeClass:
        "bg-[var(--accent-passive-tint)] text-[color:var(--accent-passive-ink)] border-[var(--accent-passive-border)]",
    };
  }
  return {
    label: t("people.strength.weak"),
    dotClass: "bg-muted-foreground/50",
    badgeClass: "bg-muted text-muted-foreground border-border/60",
  };
}

// ---------------------------------------------------------------------------
// Audio Clip Player Hook (authenticated fetch -> Blob URL -> HTMLAudioElement)
// ---------------------------------------------------------------------------

function useAudioPreview() {
  const { t } = useTranslation();
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const urlRef = useRef<string | null>(null);
  const [playingKey, setPlayingKey] = useState<string | null>(null);
  const [loadingKey, setLoadingKey] = useState<string | null>(null);
  const [audioError, setAudioError] = useState<string | null>(null);

  const stop = useCallback(() => {
    if (audioRef.current) {
      audioRef.current.pause();
      audioRef.current = null;
    }
    if (urlRef.current) {
      URL.revokeObjectURL(urlRef.current);
      urlRef.current = null;
    }
    setPlayingKey(null);
    setLoadingKey(null);
  }, []);

  useEffect(() => () => stop(), [stop]);

  const toggle = useCallback(
    async (key: string, endpoint: string) => {
      setAudioError(null);
      if (playingKey === key || loadingKey === key) {
        stop();
        return;
      }
      stop();
      setLoadingKey(key);
      try {
        const res = await apiFetch(endpoint);
        if (!res.ok) {
          setAudioError(t("people.audio.unavailable"));
          setLoadingKey(null);
          return;
        }
        const blob = await res.blob();
        const url = URL.createObjectURL(blob);
        urlRef.current = url;
        const audio = new Audio(url);
        audioRef.current = audio;
        audio.onended = () => stop();
        audio.onerror = () => {
          setAudioError(t("people.audio.playError"));
          stop();
        };
        setLoadingKey(null);
        setPlayingKey(key);
        await audio.play();
      } catch {
        setAudioError(t("people.audio.loadError"));
        stop();
      }
    },
    [loadingKey, playingKey, stop, t],
  );

  return { playingKey, loadingKey, audioError, toggle, stop };
}

// ---------------------------------------------------------------------------
// Dossier Item List (shared across Open Loops, Expertise, and Style)
// ---------------------------------------------------------------------------

function DossierItemList({
  items,
  section,
  editingKey,
  draft,
  isSaving,
  onStartEdit,
  onChangeDraft,
  onCancelEdit,
  onSaveEdit,
  onDismiss,
  onOpenMeeting,
}: {
  items: PersonDossierItemView[];
  section: DossierSection;
  editingKey: string | null;
  draft: string;
  isSaving: boolean;
  onStartEdit: (key: string, currentText: string) => void;
  onChangeDraft: (text: string) => void;
  onCancelEdit: () => void;
  onSaveEdit: (section: DossierSection, itemId: string, text: string) => void;
  onDismiss: (section: DossierSection, itemId: string) => void;
  onOpenMeeting: (meetingId: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <ul className="space-y-2.5">
      {items.map((item) => {
        const key = `${section}:${item.id}`;
        const isEditing = editingKey === key;
        return (
          <li
            key={item.id}
            className="group flex items-start justify-between gap-2 text-[14px] leading-snug"
          >
            <div className="min-w-0 flex-1">
              {isEditing ? (
                <form
                  className="flex items-center gap-1.5"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const trimmed = draft.trim();
                    if (!trimmed) return;
                    onSaveEdit(section, item.id, trimmed);
                  }}
                >
                  <Input
                    value={draft}
                    onChange={(e) => onChangeDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Escape") onCancelEdit();
                    }}
                    autoFocus
                    className="h-8 text-[13.5px]"
                  />
                  <Button
                    size="icon"
                    variant="ghost"
                    type="submit"
                    className="h-8 w-8 shrink-0"
                    disabled={!draft.trim() || isSaving}
                    title={t("people.actions.save")}
                  >
                    <Check className="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    size="icon"
                    variant="ghost"
                    type="button"
                    className="h-8 w-8 shrink-0"
                    onClick={onCancelEdit}
                    title={t("people.actions.cancel")}
                  >
                    <X className="h-3.5 w-3.5" />
                  </Button>
                </form>
              ) : (
                <>
                  <span className="text-foreground">{item.text}</span>
                  {item.citations.length > 0 ? (
                    <div className="mt-1 flex flex-wrap gap-1.5">
                      {item.citations.map((c) => (
                        <button
                          key={c.meetingId}
                          type="button"
                          onClick={() => onOpenMeeting(c.meetingId)}
                          className="bg-muted text-muted-foreground hover:text-foreground rounded px-2 py-0.5 text-[11.5px] transition-colors"
                        >
                          {c.title}
                        </button>
                      ))}
                    </div>
                  ) : null}
                </>
              )}
            </div>
            {!isEditing ? (
              <div className="mt-0.5 flex shrink-0 items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100">
                <button
                  type="button"
                  title={t("people.dossier.editItem")}
                  className="text-muted-foreground hover:text-foreground p-0.5"
                  onClick={() => onStartEdit(key, item.text)}
                >
                  <Pencil className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  title={t("people.dossier.dismissItem")}
                  className="text-muted-foreground hover:text-foreground p-0.5"
                  onClick={() => onDismiss(section, item.id)}
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            ) : null}
          </li>
        );
      })}
    </ul>
  );
}

// ---------------------------------------------------------------------------
// Main Page
// ---------------------------------------------------------------------------

export default function PeoplePage(): React.JSX.Element {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const player = useAudioPreview();

  const [activeTab, setActiveTab] = useState<"people" | "review">("people");
  const [reviewSection, setReviewSection] = useState<
    "duplicates" | "suggested" | "unknowns"
  >("duplicates");

  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [editingName, setEditingName] = useState(false);
  const [nameDraft, setNameDraft] = useState("");
  const [aliasDraft, setAliasDraft] = useState("");
  const [addingAlias, setAddingAlias] = useState(false);
  const [mergeOpen, setMergeOpen] = useState(false);
  const [mergeTargetId, setMergeTargetId] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [confirmClearAll, setConfirmClearAll] = useState(false);
  const [clusterNames, setClusterNames] = useState<Record<string, string>>({});
  const [editingSuggestionKey, setEditingSuggestionKey] = useState<
    string | null
  >(null);
  const [suggestionDraft, setSuggestionDraft] = useState("");
  const [editingMeetingKey, setEditingMeetingKey] = useState<string | null>(
    null,
  );
  const [meetingDraft, setMeetingDraft] = useState("");
  const [editingDossierKey, setEditingDossierKey] = useState<string | null>(
    null,
  );
  const [dossierItemDraft, setDossierItemDraft] = useState("");
  const [notesDraft, setNotesDraft] = useState("");
  const [notesDirty, setNotesDirty] = useState(false);
  const [banner, setBanner] = useState<{
    tone: "ok" | "error";
    text: string;
  } | null>(null);

  const { data: settings } = useQuery(settingsQueryOptions());
  const autoProfilesEnabled =
    settings?.[SETTINGS_KEYS.peopleDossierAutoEnabled] !== "false";

  const toggleAutoProfilesMutation = useMutation({
    mutationFn: async (enabled: boolean) => {
      const res = await apiFetch(
        `/api/settings/${SETTINGS_KEYS.peopleDossierAutoEnabled}`,
        {
          method: "PUT",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ value: enabled ? "true" : "false" }),
        },
      );
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["settings"] });
    },
  });

  const { data: overview, isLoading } = useQuery({
    queryKey: OVERVIEW_KEY,
    queryFn: fetchOverview,
  });

  const { data: scanStatus } = useQuery({
    queryKey: SCAN_KEY,
    queryFn: fetchScanStatus,
    refetchInterval: (q) => (q.state.data?.status === "running" ? 1500 : false),
  });

  const prevScanStatusRef = useRef<string | undefined>(undefined);
  useEffect(() => {
    const cur = scanStatus?.status;
    if (prevScanStatusRef.current === "running" && cur && cur !== "running") {
      void queryClient.invalidateQueries({ queryKey: OVERVIEW_KEY });
      if (selectedId) {
        void queryClient.invalidateQueries({
          queryKey: DETAIL_KEY(selectedId),
        });
      }
      if (cur === "done" && scanStatus) {
        setBanner({
          tone: "ok",
          text: t("people.banner.scanComplete", {
            indexed: scanStatus.indexedMeetings,
            enrolled: scanStatus.enrolledVoiceprints,
            autoMatched: scanStatus.autoMatchedSpeakers,
            suggested: scanStatus.suggestedSpeakers,
          }),
        });
      }
    }
    prevScanStatusRef.current = cur;
  }, [scanStatus, queryClient, selectedId, t]);

  const voiceprints = overview?.voiceprints ?? [];

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return voiceprints;
    return voiceprints.filter(
      (vp) =>
        vp.displayName.toLowerCase().includes(q) ||
        vp.aliases.some((a) => a.toLowerCase().includes(q)) ||
        vp.folderNames.some((f) => f.toLowerCase().includes(q)),
    );
  }, [voiceprints, search]);

  // Auto-select first person when list loads or selection disappears
  useEffect(() => {
    if (filtered.length === 0) {
      if (selectedId !== null) setSelectedId(null);
      return;
    }
    if (!selectedId || !voiceprints.some((v) => v.id === selectedId)) {
      setSelectedId(filtered[0].id);
    }
  }, [filtered, selectedId, voiceprints]);

  const { data: detail, isLoading: detailLoading } = useQuery({
    queryKey: DETAIL_KEY(selectedId ?? ""),
    queryFn: () => fetchDetail(selectedId!),
    enabled: Boolean(selectedId),
  });

  useEffect(() => {
    setNotesDraft(detail?.dossier?.userNotes ?? "");
    setNotesDirty(false);
    setEditingDossierKey(null);
  }, [detail?.dossier?.userNotes]);

  const refreshAll = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: OVERVIEW_KEY });
    if (selectedId) {
      void queryClient.invalidateQueries({ queryKey: DETAIL_KEY(selectedId) });
    }
  }, [queryClient, selectedId]);

  // Reset per-person transient UI when switching selection
  const selectPerson = (id: string) => {
    setSelectedId(id);
    setEditingName(false);
    setAddingAlias(false);
    setAliasDraft("");
    setMergeOpen(false);
    setConfirmDelete(false);
    setEditingDossierKey(null);
    setEditingMeetingKey(null);
  };

  // --- Mutations ---

  const refreshDossierMutation = useMutation({
    mutationFn: async (id: string) => {
      const res = await apiFetch(
        `/api/voiceprints/${encodeURIComponent(id)}/dossier/refresh`,
        { method: "POST" },
      );
      if (!res.ok) {
        const data = (await res.json().catch(() => ({}))) as { error?: string };
        throw new Error(data.error || `HTTP ${res.status}`);
      }
      return res.json();
    },
    onSuccess: (_data, id) => {
      setBanner({ tone: "ok", text: t("people.banner.dossierUpdated") });
      void queryClient.invalidateQueries({ queryKey: DETAIL_KEY(id) });
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const saveNotesMutation = useMutation({
    mutationFn: async ({
      id,
      userNotes,
    }: {
      id: string;
      userNotes: string;
    }) => {
      const res = await apiFetch(
        `/api/voiceprints/${encodeURIComponent(id)}/dossier/notes`,
        {
          method: "PATCH",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ userNotes }),
        },
      );
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return res.json();
    },
    onSuccess: (_data, vars) => {
      setNotesDirty(false);
      void queryClient.invalidateQueries({ queryKey: DETAIL_KEY(vars.id) });
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const dismissDossierItemMutation = useMutation({
    mutationFn: async ({
      id,
      section,
      itemId,
    }: {
      id: string;
      section: DossierSection;
      itemId: string;
    }) => {
      const res = await apiFetch(
        `/api/voiceprints/${encodeURIComponent(id)}/dossier/dismiss`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ section, itemId }),
        },
      );
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return res.json();
    },
    onSuccess: (_data, vars) => {
      void queryClient.invalidateQueries({ queryKey: DETAIL_KEY(vars.id) });
    },
  });

  const editDossierItemMutation = useMutation({
    mutationFn: async ({
      id,
      section,
      itemId,
      text,
    }: {
      id: string;
      section: DossierSection;
      itemId: string;
      text: string;
    }) => {
      const res = await apiFetch(
        `/api/voiceprints/${encodeURIComponent(id)}/dossier/edit`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ section, itemId, text }),
        },
      );
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return res.json();
    },
    onSuccess: (_data, vars) => {
      setEditingDossierKey(null);
      void queryClient.invalidateQueries({ queryKey: DETAIL_KEY(vars.id) });
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const setOwnerMutation = useMutation({
    mutationFn: async ({ id, isOwner }: { id: string; isOwner: boolean }) => {
      const res = await apiFetch(
        `/api/voiceprints/${encodeURIComponent(id)}/set-owner`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ isOwner }),
        },
      );
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return { id, isOwner };
    },
    onSuccess: ({ isOwner }) => {
      setBanner({
        tone: "ok",
        text: isOwner
          ? t("people.banner.markedOwner")
          : t("people.banner.unmarkedOwner"),
      });
      refreshAll();
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const dismissDuplicateMutation = useMutation({
    mutationFn: async ({
      sourceId,
      targetId,
    }: {
      sourceId: string;
      targetId: string;
    }) => {
      const res = await apiFetch("/api/voiceprints/dismiss-duplicate", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ aId: sourceId, bId: targetId }),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
    },
    onSuccess: () => refreshAll(),
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const scanMutation = useMutation({
    mutationFn: async () => {
      const res = await apiFetch("/api/voiceprints/scan", { method: "POST" });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return (await res.json()) as LibraryScanStatus;
    },
    onSuccess: (data) => {
      queryClient.setQueryData(SCAN_KEY, data);
      setBanner(null);
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const cancelScanMutation = useMutation({
    mutationFn: async () => {
      const res = await apiFetch("/api/voiceprints/scan/cancel", {
        method: "POST",
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return (await res.json()) as LibraryScanStatus;
    },
    onSuccess: (data) => queryClient.setQueryData(SCAN_KEY, data),
  });

  const matchAllMutation = useMutation({
    mutationFn: async () => {
      const res = await apiFetch("/api/voiceprints/match-all", {
        method: "POST",
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return (await res.json()) as {
        scannedMeetings: number;
        autoAppliedCount: number;
        suggestedCount: number;
      };
    },
    onSuccess: (r) => {
      refreshAll();
      setBanner({
        tone: "ok",
        text: t("people.banner.matchAllComplete", {
          scanned: r.scannedMeetings,
          autoApplied: r.autoAppliedCount,
          suggested: r.suggestedCount,
        }),
      });
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const patchMutation = useMutation({
    mutationFn: async (body: {
      id: string;
      displayName?: string;
      aliases?: string[];
    }) => {
      const res = await apiFetch(
        `/api/voiceprints/${encodeURIComponent(body.id)}`,
        {
          method: "PATCH",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            ...(body.displayName !== undefined
              ? { displayName: body.displayName }
              : {}),
            ...(body.aliases !== undefined ? { aliases: body.aliases } : {}),
          }),
        },
      );
      if (!res.ok) {
        const data = (await res.json().catch(() => ({}))) as { error?: string };
        throw new Error(data.error || `HTTP ${res.status}`);
      }
      return res.json();
    },
    onSuccess: () => {
      setEditingName(false);
      setAddingAlias(false);
      setAliasDraft("");
      setBanner(null);
      refreshAll();
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const mergeMutation = useMutation({
    mutationFn: async ({
      sourceId,
      targetId,
    }: {
      sourceId: string;
      targetId: string;
    }) => {
      const res = await apiFetch("/api/voiceprints/merge", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ sourceId, targetId }),
      });
      if (!res.ok) {
        const data = (await res.json().catch(() => ({}))) as { error?: string };
        throw new Error(data.error || `HTTP ${res.status}`);
      }
      return targetId;
    },
    onSuccess: (targetId) => {
      setMergeOpen(false);
      setSelectedId(targetId);
      setBanner({ tone: "ok", text: t("people.banner.merged") });
      void queryClient.invalidateQueries({ queryKey: OVERVIEW_KEY });
      void queryClient.invalidateQueries({ queryKey: DETAIL_KEY(targetId) });
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const deleteMutation = useMutation({
    mutationFn: async (id: string) => {
      const res = await apiFetch(`/api/voiceprints/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
    },
    onSuccess: () => {
      setConfirmDelete(false);
      setSelectedId(null);
      void queryClient.invalidateQueries({ queryKey: OVERVIEW_KEY });
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const clearAllMutation = useMutation({
    mutationFn: async () => {
      const res = await apiFetch("/api/voiceprints", { method: "DELETE" });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
    },
    onSuccess: () => {
      setConfirmClearAll(false);
      setSelectedId(null);
      void queryClient.invalidateQueries({ queryKey: OVERVIEW_KEY });
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const confirmSpeakerMutation = useMutation({
    mutationFn: async (body: {
      meetingId: string;
      speakerLabel: string;
      displayName: string;
    }) => {
      const res = await apiFetch("/api/voiceprints/confirm-speaker", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return (await res.json()) as {
        ok: boolean;
        enrolled?: boolean;
        indexingQueued?: boolean;
        outlierSkipped?: boolean;
        genericRoleSkipped?: boolean;
      };
    },
    onSuccess: (data, vars) => {
      setEditingSuggestionKey(null);
      setEditingMeetingKey(null);
      if (data.indexingQueued) {
        setBanner({
          tone: "ok",
          text: t("people.banner.confirmedIndexing", {
            name: vars.displayName,
          }),
        });
        setTimeout(() => refreshAll(), 4000);
      } else if (data.outlierSkipped) {
        setBanner({
          tone: "ok",
          text: t("people.banner.confirmedOutlier", {
            name: vars.displayName,
          }),
        });
      } else if (data.genericRoleSkipped) {
        setBanner({
          tone: "ok",
          text: t("people.banner.confirmedGenericRole", {
            name: vars.displayName,
          }),
        });
      } else if (data.enrolled) {
        setBanner({
          tone: "ok",
          text: t("people.banner.confirmedEnrolled", {
            name: vars.displayName,
          }),
        });
      }
      refreshAll();
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const unassignSpeakerMutation = useMutation({
    mutationFn: async (body: {
      meetingId: string;
      speakerLabel: string;
      voiceprintId?: string;
    }) => {
      const res = await apiFetch("/api/voiceprints/unassign-speaker", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ ...body, reject: true }),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return (await res.json()) as { ok: boolean; rebuilt: boolean };
    },
    onSuccess: (data) => {
      setEditingMeetingKey(null);
      setBanner({
        tone: "ok",
        text: data.rebuilt
          ? t("people.banner.unassignedRebuilt")
          : t("people.banner.unassigned"),
      });
      refreshAll();
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const markNoiseMutation = useMutation({
    mutationFn: async (
      appearances: { meetingId: string; speakerLabel: string }[],
    ) => {
      const res = await apiFetch("/api/voiceprints/mark-noise", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ appearances }),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return (await res.json()) as {
        ok: boolean;
        markedCount: number;
        rebuiltVoiceprints: number;
      };
    },
    onSuccess: (data) => {
      player.stop();
      setEditingMeetingKey(null);
      setEditingSuggestionKey(null);
      setBanner({
        tone: "ok",
        text:
          data.rebuiltVoiceprints > 0
            ? t("people.banner.markedNoiseRebuilt")
            : t("people.banner.markedNoise"),
      });
      refreshAll();
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const dismissSuggestionMutation = useMutation({
    mutationFn: async (body: { meetingId: string; speakerLabel: string }) => {
      const res = await apiFetch("/api/voiceprints/dismiss-suggestion", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
    },
    onSuccess: () => refreshAll(),
  });

  const assignClusterMutation = useMutation({
    mutationFn: async (body: {
      clusterId: string;
      displayName: string;
      appearances: { meetingId: string; speakerLabel: string }[];
    }) => {
      const res = await apiFetch("/api/voiceprints/assign-cluster", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          displayName: body.displayName,
          appearances: body.appearances,
        }),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return body;
    },
    onSuccess: (body) => {
      setClusterNames((prev) => {
        const next = { ...prev };
        delete next[body.clusterId];
        return next;
      });
      setBanner({
        tone: "ok",
        text: t("people.banner.clusterAssigned", {
          name: body.displayName,
          count: body.appearances.length,
        }),
      });
      refreshAll();
    },
    onError: (err: Error) => setBanner({ tone: "error", text: err.message }),
  });

  const duplicatePairs = useMemo(
    () =>
      (overview?.similarPairs ?? []).filter(
        (p) => p.kind === "likely_duplicate",
      ),
    [overview?.similarPairs],
  );
  const pendingSuggestions = overview?.pendingSuggestions ?? [];
  const recurringUnknowns = overview?.recurringUnknowns ?? [];
  const unindexedCount = overview?.unindexedMeetingCount ?? 0;
  const isScanning = scanStatus?.status === "running";

  const totalReviewCount =
    duplicatePairs.length +
    pendingSuggestions.length +
    recurringUnknowns.length;

  const openReviewTab = () => {
    setActiveTab("review");
    if (reviewSection === "duplicates" && duplicatePairs.length === 0) {
      if (pendingSuggestions.length > 0) setReviewSection("suggested");
      else if (recurringUnknowns.length > 0) setReviewSection("unknowns");
    } else if (
      reviewSection === "suggested" &&
      pendingSuggestions.length === 0
    ) {
      if (duplicatePairs.length > 0) setReviewSection("duplicates");
      else if (recurringUnknowns.length > 0) setReviewSection("unknowns");
    } else if (reviewSection === "unknowns" && recurringUnknowns.length === 0) {
      if (duplicatePairs.length > 0) setReviewSection("duplicates");
      else if (pendingSuggestions.length > 0) setReviewSection("suggested");
    }
  };

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {/* Shared datalist for autocomplete on Suggested [Change] & Unknown voices */}
      <datalist id="people-known-names">
        {voiceprints.map((vp) => (
          <option key={vp.id} value={vp.displayName} />
        ))}
      </datalist>

      {/* Top header */}
      <div className="border-border/50 flex shrink-0 flex-wrap items-center justify-between gap-3 border-b px-6 pt-4 pb-3">
        <div>
          <h1 className="display text-foreground text-[28px] font-medium leading-tight tracking-[-0.02em]">
            {t("people.title")}
          </h1>
          <p className="text-muted-foreground mt-0.5 text-[13px]">
            {t("people.subtitle")}
          </p>
        </div>

        <div className="mr-8 flex flex-wrap items-center gap-2">
          <div className="border-border/60 bg-card/50 flex items-center gap-2 rounded-lg border px-2.5 py-1 text-[12.5px]">
            <span className="text-muted-foreground">
              {t("people.autoProfiles")}
            </span>
            <Switch
              checked={autoProfilesEnabled}
              onCheckedChange={(on) => toggleAutoProfilesMutation.mutate(on)}
              aria-label={t("people.autoProfilesAria")}
            />
          </div>
          {isScanning ? (
            <Button
              size="sm"
              variant="outline"
              onClick={() => cancelScanMutation.mutate()}
              disabled={cancelScanMutation.isPending}
            >
              <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
              {t("people.cancelScan")}
            </Button>
          ) : (
            <Button
              size="sm"
              variant="outline"
              onClick={() => scanMutation.mutate()}
              disabled={scanMutation.isPending}
              title={t("people.scanLibraryTitle")}
            >
              <Sparkles className="mr-1.5 h-3.5 w-3.5" />
              {t("people.scanLibrary")}
              {unindexedCount > 0 ? (
                <span className="bg-primary/15 text-primary ml-1.5 rounded-full px-1.5 py-0.5 text-[11px] font-medium tabular-nums">
                  {unindexedCount}
                </span>
              ) : null}
            </Button>
          )}

          {voiceprints.length > 0 && !isScanning ? (
            <Button
              size="sm"
              variant="outline"
              onClick={() => matchAllMutation.mutate()}
              disabled={matchAllMutation.isPending}
              title={t("people.matchUnnamedTitle")}
            >
              <RefreshCw
                className={cn(
                  "mr-1.5 h-3.5 w-3.5",
                  matchAllMutation.isPending && "animate-spin",
                )}
              />
              {t("people.matchUnnamed")}
            </Button>
          ) : null}
        </div>
      </div>

      {/* Primary View Tabs: People | Review */}
      <div className="border-border/50 bg-background/60 flex shrink-0 items-center gap-1 border-b px-6">
        <button
          type="button"
          onClick={() => setActiveTab("people")}
          className={cn(
            "relative flex items-center gap-2 px-3 py-2.5 text-[13.5px] font-medium transition-colors",
            activeTab === "people"
              ? "text-foreground"
              : "text-muted-foreground hover:text-foreground",
          )}
        >
          <span>{t("people.tabs.people")}</span>
          <span className="bg-muted text-muted-foreground rounded-full px-1.5 py-0.5 text-[11px] tabular-nums">
            {voiceprints.length}
          </span>
          {activeTab === "people" ? (
            <span className="bg-primary absolute right-2 bottom-0 left-2 h-0.5 rounded-full" />
          ) : null}
        </button>

        <button
          type="button"
          onClick={openReviewTab}
          className={cn(
            "relative flex items-center gap-2 px-3 py-2.5 text-[13.5px] font-medium transition-colors",
            activeTab === "review"
              ? "text-foreground"
              : "text-muted-foreground hover:text-foreground",
          )}
        >
          <span>{t("people.tabs.review")}</span>
          {totalReviewCount > 0 ? (
            <span className="rounded-full bg-[var(--feedback-warning-tint)] px-1.5 py-0.5 text-[11px] font-medium text-[color:var(--feedback-warning)] tabular-nums">
              {totalReviewCount}
            </span>
          ) : (
            <span className="bg-muted text-muted-foreground rounded-full px-1.5 py-0.5 text-[11px] tabular-nums">
              0
            </span>
          )}
          {activeTab === "review" ? (
            <span className="bg-primary absolute right-2 bottom-0 left-2 h-0.5 rounded-full" />
          ) : null}
        </button>
      </div>

      {/* Live Scan Progress Bar */}
      {isScanning && scanStatus ? (
        <div className="border-border/50 bg-primary/5 flex shrink-0 items-center justify-between gap-4 border-b px-6 py-2.5 text-[13px]">
          <div className="flex min-w-0 items-center gap-2.5">
            <Loader2 className="text-primary h-4 w-4 shrink-0 animate-spin" />
            <span className="text-foreground truncate font-medium">
              {scanStatus.phase === "indexing"
                ? scanStatus.currentMeetingTitle
                  ? t("people.scan.indexingWithTitle", {
                      processed: scanStatus.processedMeetings,
                      total: scanStatus.totalMeetings,
                      title: scanStatus.currentMeetingTitle,
                    })
                  : t("people.scan.indexing", {
                      processed: scanStatus.processedMeetings,
                      total: scanStatus.totalMeetings,
                    })
                : scanStatus.phase === "enrolling"
                  ? t("people.scan.enrolling")
                  : t("people.scan.matching")}
            </span>
          </div>
          <span className="text-muted-foreground shrink-0 text-[12px] tabular-nums">
            {t("people.scan.summary", {
              indexed: scanStatus.indexedMeetings,
              enrolled: scanStatus.enrolledVoiceprints,
            })}
          </span>
        </div>
      ) : null}

      {/* Feedback / Audio Error Banner */}
      {banner || player.audioError ? (
        <div
          className={cn(
            "flex shrink-0 items-center justify-between gap-3 border-b px-6 py-2 text-[13px]",
            banner?.tone === "error" || player.audioError
              ? "border-destructive/30 bg-[var(--feedback-destructive-tint)] text-destructive"
              : "border-[var(--feedback-success)]/30 bg-[var(--feedback-success-tint)] text-[color:var(--feedback-success)]",
          )}
        >
          <span>{player.audioError ?? banner?.text}</span>
          <button
            type="button"
            className="opacity-70 hover:opacity-100"
            onClick={() => setBanner(null)}
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ) : null}

      {/* Tab Body */}
      {activeTab === "review" ? (
        /* Full-height Review Queue */
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
          <div className="border-border/40 bg-muted/20 flex shrink-0 flex-wrap items-center gap-2 border-b px-6 py-3">
            {(
              [
                {
                  id: "duplicates",
                  label: t("people.review.duplicates"),
                  count: duplicatePairs.length,
                },
                {
                  id: "suggested",
                  label: t("people.review.suggested"),
                  count: pendingSuggestions.length,
                },
                {
                  id: "unknowns",
                  label: t("people.review.unknowns"),
                  count: recurringUnknowns.length,
                },
              ] as const
            ).map((pill) => {
              const active = reviewSection === pill.id;
              return (
                <button
                  key={pill.id}
                  type="button"
                  onClick={() => setReviewSection(pill.id)}
                  className={cn(
                    "flex items-center gap-2 rounded-full border px-3.5 py-1.5 text-[13px] font-medium transition-colors",
                    active
                      ? "border-primary/40 bg-primary/12 text-foreground"
                      : "border-border/60 bg-card/50 text-muted-foreground hover:text-foreground",
                  )}
                >
                  <span>{pill.label}</span>
                  <span
                    className={cn(
                      "rounded-full px-1.5 py-0.5 text-[11px] tabular-nums",
                      active
                        ? "bg-primary/20 text-primary"
                        : "bg-muted text-muted-foreground",
                    )}
                  >
                    {pill.count}
                  </span>
                </button>
              );
            })}
          </div>

          <div className="flex-1 overflow-y-auto px-6 py-5">
            <div className="mx-auto max-w-4xl space-y-3">
              {totalReviewCount === 0 ? (
                <div className="text-muted-foreground flex flex-col items-center justify-center py-20 text-center">
                  <CheckCircle2 className="mb-3 h-9 w-9 text-[color:var(--feedback-success)]/75" />
                  <p className="text-foreground text-[15px] font-medium">
                    {t("people.review.allCaughtUpTitle")}
                  </p>
                  <p className="mt-1 text-[13.5px]">
                    {t("people.review.allCaughtUpDesc")}
                  </p>
                </div>
              ) : reviewSection === "duplicates" ? (
                duplicatePairs.length === 0 ? (
                  <p className="text-muted-foreground py-12 text-center text-[13.5px]">
                    {t("people.review.noDuplicates")}
                  </p>
                ) : (
                  duplicatePairs.map((pair) => {
                    const srcKey = `dup:${pair.sourceId}`;
                    const tgtKey = `dup:${pair.targetId}`;
                    return (
                      <div
                        key={`${pair.sourceId}-${pair.targetId}`}
                        className="border-[var(--feedback-warning)]/30 bg-[var(--feedback-warning-tint)]/60 flex flex-wrap items-center justify-between gap-3 rounded-[10px] border px-4 py-3.5 text-[13.5px]"
                      >
                        <div className="flex flex-wrap items-center gap-2">
                          <AlertTriangle className="h-4 w-4 shrink-0 text-[color:var(--feedback-warning)]" />
                          <Button
                            size="icon"
                            variant="outline"
                            className="h-7 w-7 shrink-0"
                            title={t("people.review.listenTo", {
                              name: pair.sourceName,
                            })}
                            onClick={() =>
                              void player.toggle(
                                srcKey,
                                `/api/voiceprints/${encodeURIComponent(pair.sourceId)}/audio`,
                              )
                            }
                          >
                            {player.loadingKey === srcKey ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : player.playingKey === srcKey ? (
                              <Square className="h-3 w-3 fill-current" />
                            ) : (
                              <Play className="h-3 w-3 fill-current" />
                            )}
                          </Button>
                          <strong className="text-foreground">
                            {pair.sourceName}
                          </strong>
                          <span className="text-muted-foreground">
                            {t("people.review.and")}
                          </span>
                          <Button
                            size="icon"
                            variant="outline"
                            className="h-7 w-7 shrink-0"
                            title={t("people.review.listenTo", {
                              name: pair.targetName,
                            })}
                            onClick={() =>
                              void player.toggle(
                                tgtKey,
                                `/api/voiceprints/${encodeURIComponent(pair.targetId)}/audio`,
                              )
                            }
                          >
                            {player.loadingKey === tgtKey ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : player.playingKey === tgtKey ? (
                              <Square className="h-3 w-3 fill-current" />
                            ) : (
                              <Play className="h-3 w-3 fill-current" />
                            )}
                          </Button>
                          <strong className="text-foreground">
                            {pair.targetName}
                          </strong>
                          <span className="bg-[var(--feedback-warning-tint)] rounded-full px-2 py-0.5 text-[12px] font-medium text-[color:var(--feedback-warning)] tabular-nums">
                            {t("people.review.alike", {
                              pct: Math.round(pair.similarity * 100),
                            })}
                          </span>
                        </div>
                        <div className="flex shrink-0 items-center gap-2">
                          <Button
                            size="sm"
                            variant="outline"
                            className="h-8 text-[12.5px]"
                            disabled={mergeMutation.isPending}
                            onClick={() =>
                              mergeMutation.mutate({
                                sourceId: pair.targetId,
                                targetId: pair.sourceId,
                              })
                            }
                          >
                            <GitMerge className="mr-1.5 h-3.5 w-3.5" />
                            {t("people.review.mergeInto", {
                              name: pair.sourceName,
                            })}
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            className="text-muted-foreground h-8 text-[12.5px]"
                            disabled={dismissDuplicateMutation.isPending}
                            onClick={() =>
                              dismissDuplicateMutation.mutate({
                                sourceId: pair.sourceId,
                                targetId: pair.targetId,
                              })
                            }
                          >
                            {t("people.review.notSamePerson")}
                          </Button>
                        </div>
                      </div>
                    );
                  })
                )
              ) : reviewSection === "suggested" ? (
                pendingSuggestions.length === 0 ? (
                  <p className="text-muted-foreground py-12 text-center text-[13.5px]">
                    {t("people.review.noSuggested")}
                  </p>
                ) : (
                  pendingSuggestions.map((s) => {
                    const playKey = `sug:${s.meetingId}:${s.speakerLabel}`;
                    const isPlaying = player.playingKey === playKey;
                    const isLoadingClip = player.loadingKey === playKey;
                    const isEditing = editingSuggestionKey === playKey;
                    return (
                      <div
                        key={playKey}
                        className="border-border/60 bg-card/50 flex flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-3 text-[13.5px]"
                      >
                        <div className="flex min-w-0 flex-1 items-center gap-2.5">
                          {s.hasAudio ? (
                            <Button
                              size="icon"
                              variant="outline"
                              className="h-8 w-8 shrink-0"
                              title={t("people.review.listenSample")}
                              onClick={() =>
                                void player.toggle(
                                  playKey,
                                  `/api/voiceprints/speaker-audio/${encodeURIComponent(s.meetingId)}/${encodeURIComponent(s.speakerLabel)}`,
                                )
                              }
                            >
                              {isLoadingClip ? (
                                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                              ) : isPlaying ? (
                                <Square className="h-3 w-3 fill-current" />
                              ) : (
                                <Play className="h-3 w-3 fill-current" />
                              )}
                            </Button>
                          ) : null}
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="text-muted-foreground text-[12.5px]">
                                {s.speakerLabel}
                              </span>
                              <span className="text-muted-foreground">→</span>
                              <strong className="text-foreground">
                                {s.suggestedName}
                              </strong>
                              {s.confidence !== null ? (
                                <span className="bg-muted text-muted-foreground rounded px-1.5 py-0.5 text-[11.5px] tabular-nums">
                                  {Math.round(s.confidence * 100)}%
                                </span>
                              ) : null}
                            </div>
                            <button
                              type="button"
                              onClick={() =>
                                navigate(
                                  `/meetings?meeting=${encodeURIComponent(s.meetingId)}`,
                                )
                              }
                              className="text-muted-foreground hover:text-foreground mt-0.5 block truncate text-left text-[12.5px] hover:underline"
                            >
                              {s.meetingTitle}
                              {s.folderName ? ` · ${s.folderName}` : ""} ·{" "}
                              {formatDate(s.startedAt)}
                            </button>
                          </div>
                        </div>

                        {isEditing ? (
                          <form
                            className="flex shrink-0 items-center gap-1.5"
                            onSubmit={(e) => {
                              e.preventDefault();
                              const trimmed = suggestionDraft.trim();
                              if (!trimmed) return;
                              confirmSpeakerMutation.mutate({
                                meetingId: s.meetingId,
                                speakerLabel: s.speakerLabel,
                                displayName: trimmed,
                              });
                            }}
                          >
                            <Input
                              list="people-known-names"
                              value={suggestionDraft}
                              onChange={(e) =>
                                setSuggestionDraft(e.target.value)
                              }
                              onKeyDown={(e) => {
                                if (e.key === "Escape") {
                                  setEditingSuggestionKey(null);
                                }
                              }}
                              placeholder={t(
                                "people.review.correctNamePlaceholder",
                              )}
                              autoFocus
                              className="h-8 w-48 text-[13px]"
                            />
                            <Button
                              size="sm"
                              type="submit"
                              className="h-8 px-3 text-[12.5px]"
                              disabled={
                                !suggestionDraft.trim() ||
                                confirmSpeakerMutation.isPending
                              }
                            >
                              {t("people.actions.save")}
                            </Button>
                            <Button
                              size="icon"
                              type="button"
                              variant="ghost"
                              className="h-8 w-8"
                              onClick={() => setEditingSuggestionKey(null)}
                            >
                              <X className="h-3.5 w-3.5" />
                            </Button>
                          </form>
                        ) : (
                          <div className="flex shrink-0 items-center gap-1.5">
                            <Button
                              size="sm"
                              variant="secondary"
                              className="h-8 px-3 text-[12.5px]"
                              disabled={confirmSpeakerMutation.isPending}
                              onClick={() =>
                                confirmSpeakerMutation.mutate({
                                  meetingId: s.meetingId,
                                  speakerLabel: s.speakerLabel,
                                  displayName: s.suggestedName,
                                })
                              }
                            >
                              <Check className="mr-1 h-3.5 w-3.5" />
                              {t("people.review.confirm")}
                            </Button>
                            <Button
                              size="sm"
                              variant="outline"
                              className="h-8 px-2.5 text-[12.5px]"
                              title={t("people.review.changeTitle")}
                              onClick={() => {
                                setEditingSuggestionKey(playKey);
                                setSuggestionDraft("");
                              }}
                            >
                              <Pencil className="mr-1 h-3 w-3" />
                              {t("people.review.change")}
                            </Button>
                            <Button
                              size="icon"
                              variant="ghost"
                              className="text-muted-foreground hover:text-destructive h-8 w-8"
                              title={t("people.noise.tooltip")}
                              disabled={markNoiseMutation.isPending}
                              onClick={() =>
                                markNoiseMutation.mutate([
                                  {
                                    meetingId: s.meetingId,
                                    speakerLabel: s.speakerLabel,
                                  },
                                ])
                              }
                            >
                              <VolumeX className="h-3.5 w-3.5" />
                            </Button>
                            <Button
                              size="icon"
                              variant="ghost"
                              className="text-muted-foreground h-8 w-8"
                              title={t("people.review.dismissTitle")}
                              onClick={() =>
                                dismissSuggestionMutation.mutate({
                                  meetingId: s.meetingId,
                                  speakerLabel: s.speakerLabel,
                                })
                              }
                            >
                              <X className="h-3.5 w-3.5" />
                            </Button>
                          </div>
                        )}
                      </div>
                    );
                  })
                )
              ) : recurringUnknowns.length === 0 ? (
                <p className="text-muted-foreground py-12 text-center text-[13.5px]">
                  {t("people.review.noUnknowns")}
                </p>
              ) : (
                recurringUnknowns.map((cluster) => {
                  const firstWithAudio = cluster.appearances.find(
                    (a) => a.hasAudio,
                  );
                  const playKey = `unk:${cluster.clusterId}`;
                  const isPlaying = player.playingKey === playKey;
                  const isLoadingClip = player.loadingKey === playKey;
                  const draft = clusterNames[cluster.clusterId] ?? "";
                  return (
                    <div
                      key={cluster.clusterId}
                      className="border-border/60 bg-card/50 flex flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-3.5 text-[13.5px]"
                    >
                      <div className="flex min-w-0 items-center gap-3">
                        {firstWithAudio ? (
                          <Button
                            size="icon"
                            variant="outline"
                            className="h-8 w-8 shrink-0"
                            title={t("people.review.listenVoice")}
                            onClick={() =>
                              void player.toggle(
                                playKey,
                                `/api/voiceprints/speaker-audio/${encodeURIComponent(firstWithAudio.meetingId)}/${encodeURIComponent(firstWithAudio.speakerLabel)}`,
                              )
                            }
                          >
                            {isLoadingClip ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : isPlaying ? (
                              <Square className="h-3 w-3 fill-current" />
                            ) : (
                              <Play className="h-3 w-3 fill-current" />
                            )}
                          </Button>
                        ) : null}
                        <div className="min-w-0">
                          <div className="text-foreground font-medium">
                            {t("people.review.unknownVoiceMeetings", {
                              count: cluster.meetingCount,
                            })}
                          </div>
                          <div className="text-muted-foreground mt-0.5 text-[12.5px]">
                            {formatSpeechDuration(cluster.totalSpeechMs)}
                            {cluster.folderNames.length > 0
                              ? ` · ${cluster.folderNames.join(", ")}`
                              : ""}
                          </div>
                        </div>
                      </div>
                      <form
                        className="flex shrink-0 items-center gap-2"
                        onSubmit={(e) => {
                          e.preventDefault();
                          const trimmed = draft.trim();
                          if (!trimmed) return;
                          assignClusterMutation.mutate({
                            clusterId: cluster.clusterId,
                            displayName: trimmed,
                            appearances: cluster.appearances.map((a) => ({
                              meetingId: a.meetingId,
                              speakerLabel: a.speakerLabel,
                            })),
                          });
                        }}
                      >
                        <Input
                          list="people-known-names"
                          value={draft}
                          onChange={(e) =>
                            setClusterNames((prev) => ({
                              ...prev,
                              [cluster.clusterId]: e.target.value,
                            }))
                          }
                          placeholder={t("people.review.whoIsThisPlaceholder")}
                          className="h-8 w-48 text-[13px]"
                        />
                        <Button
                          size="sm"
                          type="submit"
                          className="h-8 px-3 text-[12.5px]"
                          disabled={
                            !draft.trim() || assignClusterMutation.isPending
                          }
                        >
                          {t("people.review.nameAll", {
                            count: cluster.meetingCount,
                          })}
                        </Button>
                        <Button
                          size="sm"
                          type="button"
                          variant="ghost"
                          className="text-muted-foreground hover:text-destructive h-8 px-2.5 text-[12.5px]"
                          title={t("people.noise.tooltip")}
                          disabled={markNoiseMutation.isPending}
                          onClick={() =>
                            markNoiseMutation.mutate(
                              cluster.appearances.map((a) => ({
                                meetingId: a.meetingId,
                                speakerLabel: a.speakerLabel,
                              })),
                            )
                          }
                        >
                          <VolumeX className="mr-1 h-3.5 w-3.5" />
                          {t("people.noise.button")}
                        </Button>
                      </form>
                    </div>
                  );
                })
              )}
            </div>
          </div>
        </div>
      ) : (
        /* Master-Detail People Tab */
        <div className="flex min-h-0 flex-1 overflow-hidden">
          {/* Left Rail: People List */}
          <div className="border-border/50 flex w-[310px] shrink-0 flex-col border-r">
            <div className="border-border/40 border-b p-3">
              <div className="relative">
                <Search className="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2" />
                <Input
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  placeholder={t("people.searchPlaceholder")}
                  className="h-8.5 pl-8 text-[13px]"
                />
              </div>
            </div>

            <div className="flex-1 overflow-y-auto p-2">
              {isLoading ? (
                <div className="text-muted-foreground px-3 py-8 text-center text-[13px]">
                  {t("people.loading")}
                </div>
              ) : filtered.length === 0 ? (
                <div className="px-3 py-10 text-center">
                  <Users className="text-muted-foreground/50 mx-auto mb-2.5 h-7 w-7" />
                  <p className="text-foreground text-[13.5px] font-medium">
                    {voiceprints.length === 0
                      ? t("people.emptyTitle")
                      : t("people.noMatchTitle")}
                  </p>
                  <p className="text-muted-foreground mt-1 text-[12.5px]">
                    {voiceprints.length === 0
                      ? unindexedCount > 0
                        ? t("people.emptyScanHint", { count: unindexedCount })
                        : t("people.emptyConfirmHint")
                      : t("people.noMatchHint")}
                  </p>
                </div>
              ) : (
                <div className="space-y-2 p-1">
                  {filtered.map((vp) => {
                    const active = vp.id === selectedId;
                    const sm = strengthMeta(vp.strength, t);
                    return (
                      <button
                        key={vp.id}
                        type="button"
                        onClick={() => selectPerson(vp.id)}
                        className={cn(
                          "flex w-full items-center gap-2.5 rounded-[10px] border px-3 py-2.5 text-left transition-colors",
                          active
                            ? "border-[var(--accent-passive-border)] bg-[var(--accent-passive-tint)] text-[color:var(--accent-passive-ink)]"
                            : "border-border/80 bg-card text-foreground hover:border-foreground/25",
                        )}
                      >
                        <div className="bg-muted text-foreground/80 relative flex h-8.5 w-8.5 shrink-0 items-center justify-center rounded-full text-[11.5px] font-semibold">
                          {initials(vp.displayName)}
                          <span
                            title={t("people.voiceprintStrengthTitle", {
                              strength: sm.label,
                            })}
                            className={cn(
                              "ring-background absolute -right-0.5 -bottom-0.5 h-2.5 w-2.5 rounded-full ring-2",
                              sm.dotClass,
                            )}
                          />
                        </div>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="truncate text-[13.5px] font-medium">
                              {vp.displayName}
                            </span>
                            {vp.isOwner ? (
                              <span className="bg-secondary text-foreground shrink-0 rounded-full px-1.5 py-0.5 text-[10.5px] font-medium">
                                {t("people.meBadge")}
                              </span>
                            ) : null}
                          </div>
                          <div className="text-muted-foreground flex items-center gap-1.5 truncate text-[12px]">
                            <span>
                              {t("people.meetingCount", {
                                count: vp.meetingCount,
                              })}
                            </span>
                            <span>·</span>
                            <span>
                              {formatSpeechDuration(vp.totalSpeechMs)}
                            </span>
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>

            {/* Left Rail Footer: Clear all (safely away from window controls) */}
            {voiceprints.length > 0 ? (
              <div className="border-border/40 flex shrink-0 items-center justify-between border-t px-3 py-2">
                {confirmClearAll ? (
                  <div className="flex w-full items-center justify-between gap-1.5">
                    <Button
                      size="sm"
                      variant="destructive"
                      className="h-7 text-[12px]"
                      disabled={clearAllMutation.isPending}
                      onClick={() => clearAllMutation.mutate()}
                    >
                      {t("people.confirmClearAll")}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-7 text-[12px]"
                      onClick={() => setConfirmClearAll(false)}
                    >
                      {t("people.actions.cancel")}
                    </Button>
                  </div>
                ) : (
                  <Button
                    size="sm"
                    variant="ghost"
                    className="text-muted-foreground hover:text-destructive h-7 px-2 text-[12px]"
                    onClick={() => setConfirmClearAll(true)}
                  >
                    <Trash2 className="mr-1.5 h-3 w-3" />
                    {t("people.clearAll")}
                  </Button>
                )}
              </div>
            ) : null}
          </div>

          {/* Right Pane: Person Detail */}
          <div className="flex-1 overflow-y-auto px-8 py-6">
            {!selectedId ? (
              <div className="text-muted-foreground flex h-full flex-col items-center justify-center text-center text-[14px]">
                <Users className="mb-3 h-8 w-8 opacity-40" />
                <p>{t("people.selectPrompt")}</p>
              </div>
            ) : detailLoading || !detail ? (
              <div className="text-muted-foreground py-12 text-center text-[14px]">
                {t("people.loadingDetail")}
              </div>
            ) : (
              <div className="mx-auto max-w-4xl space-y-6">
                {/* Person Header */}
                <div className="flex flex-wrap items-start justify-between gap-4">
                  <div className="flex min-w-0 items-center gap-3.5">
                    <div className="bg-muted text-foreground flex h-12 w-12 shrink-0 items-center justify-center rounded-full text-[15px] font-semibold">
                      {initials(detail.displayName)}
                    </div>
                    <div className="min-w-0">
                      {editingName ? (
                        <form
                          className="flex items-center gap-1.5"
                          onSubmit={(e) => {
                            e.preventDefault();
                            const trimmed = nameDraft.trim();
                            if (!trimmed) return;
                            patchMutation.mutate({
                              id: detail.id,
                              displayName: trimmed,
                            });
                          }}
                        >
                          <Input
                            value={nameDraft}
                            onChange={(e) => setNameDraft(e.target.value)}
                            autoFocus
                            className="h-8.5 w-64 text-[14.5px]"
                          />
                          <Button
                            size="icon"
                            variant="ghost"
                            type="submit"
                            className="h-8 w-8"
                            disabled={patchMutation.isPending}
                          >
                            <Check className="h-4 w-4" />
                          </Button>
                          <Button
                            size="icon"
                            variant="ghost"
                            type="button"
                            className="h-8 w-8"
                            onClick={() => setEditingName(false)}
                          >
                            <X className="h-4 w-4" />
                          </Button>
                        </form>
                      ) : (
                        <div className="flex items-center gap-2">
                          <h2 className="text-foreground truncate text-[22px] font-semibold tracking-tight">
                            {detail.displayName}
                          </h2>
                          {detail.isOwner ? (
                            <span className="bg-primary/15 text-primary rounded-full px-2 py-0.5 text-[11.5px] font-medium">
                              {t("people.meBadge")}
                            </span>
                          ) : null}
                          <Button
                            size="icon"
                            variant="ghost"
                            className="text-muted-foreground h-7 w-7"
                            title={t("people.renameTitle")}
                            onClick={() => {
                              setNameDraft(detail.displayName);
                              setEditingName(true);
                            }}
                          >
                            <Pencil className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      )}
                      <div className="mt-1 flex flex-wrap items-center gap-2 text-[12.5px]">
                        <span
                          className={cn(
                            "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11.5px] font-medium",
                            strengthMeta(detail.strength, t).badgeClass,
                          )}
                        >
                          <Mic className="h-3 w-3" />
                          {t("people.voiceprintLabel", {
                            strength: strengthMeta(detail.strength, t).label,
                          })}
                        </span>
                        <span className="text-muted-foreground">
                          {t("people.sampleMeta", {
                            count: detail.sampleCount,
                            date: formatDate(detail.updatedAt),
                          })}
                        </span>
                      </div>
                    </div>
                  </div>

                  {/* Primary Actions */}
                  <div className="flex flex-wrap items-center gap-2">
                    {detail.hasAudioSample ? (
                      <Button
                        size="sm"
                        variant={
                          player.playingKey === `vp:${detail.id}`
                            ? "secondary"
                            : "default"
                        }
                        onClick={() =>
                          void player.toggle(
                            `vp:${detail.id}`,
                            `/api/voiceprints/${encodeURIComponent(detail.id)}/audio`,
                          )
                        }
                      >
                        {player.loadingKey === `vp:${detail.id}` ? (
                          <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
                        ) : player.playingKey === `vp:${detail.id}` ? (
                          <Square className="mr-1.5 h-3 w-3 fill-current" />
                        ) : (
                          <Play className="mr-1.5 h-3 w-3 fill-current" />
                        )}
                        {player.playingKey === `vp:${detail.id}`
                          ? t("people.stop")
                          : t("people.listenToVoice")}
                      </Button>
                    ) : null}

                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() =>
                        navigate(
                          `/ask?q=${encodeURIComponent(t("people.askPrompt", { name: detail.displayName }))}`,
                        )
                      }
                    >
                      <MessageSquareText className="mr-1.5 h-3.5 w-3.5" />
                      {t("people.askAbout", {
                        name: detail.displayName.split(/[\s@]/)[0],
                      })}
                    </Button>

                    <Button
                      size="sm"
                      variant={detail.isOwner ? "secondary" : "outline"}
                      disabled={setOwnerMutation.isPending}
                      title={
                        detail.isOwner
                          ? t("people.unmarkOwnerTitle")
                          : t("people.markOwnerTitle")
                      }
                      onClick={() =>
                        setOwnerMutation.mutate({
                          id: detail.id,
                          isOwner: !detail.isOwner,
                        })
                      }
                    >
                      <UserCheck className="mr-1.5 h-3.5 w-3.5" />
                      {detail.isOwner
                        ? t("people.thatsMe")
                        : t("people.thisIsMe")}
                    </Button>

                    {voiceprints.length > 1 ? (
                      <Button
                        size="icon"
                        variant="outline"
                        className="h-8 w-8"
                        title={t("people.mergeTitle")}
                        onClick={() => {
                          const firstOther = voiceprints.find(
                            (v) => v.id !== detail.id,
                          );
                          setMergeTargetId(firstOther?.id ?? "");
                          setMergeOpen((v) => !v);
                          setConfirmDelete(false);
                        }}
                      >
                        <GitMerge className="h-3.5 w-3.5" />
                      </Button>
                    ) : null}

                    {confirmDelete ? (
                      <div className="flex items-center gap-1">
                        <Button
                          size="sm"
                          variant="destructive"
                          className="h-8 text-[12.5px]"
                          disabled={deleteMutation.isPending}
                          onClick={() => deleteMutation.mutate(detail.id)}
                        >
                          {t("people.delete")}
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          className="h-8 text-[12.5px]"
                          onClick={() => setConfirmDelete(false)}
                        >
                          {t("people.actions.cancel")}
                        </Button>
                      </div>
                    ) : (
                      <Button
                        size="icon"
                        variant="ghost"
                        className="text-muted-foreground hover:text-destructive h-8 w-8"
                        title={t("people.deleteTitle")}
                        onClick={() => {
                          setConfirmDelete(true);
                          setMergeOpen(false);
                        }}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    )}
                  </div>
                </div>

                {/* Inline Merge Picker */}
                {mergeOpen ? (
                  <div className="border-border/60 bg-muted/30 flex flex-wrap items-center gap-2 rounded-lg border px-4 py-3 text-[13px]">
                    <span className="text-muted-foreground">
                      {t("people.mergeIntoPrefix", {
                        name: detail.displayName,
                      })}
                    </span>
                    <Select
                      value={mergeTargetId}
                      onValueChange={setMergeTargetId}
                    >
                      <SelectTrigger className="h-8 min-w-44 text-[13px]">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {voiceprints
                          .filter((v) => v.id !== detail.id)
                          .map((v) => (
                            <SelectItem key={v.id} value={v.id}>
                              {v.displayName}
                            </SelectItem>
                          ))}
                      </SelectContent>
                    </Select>
                    <Button
                      size="sm"
                      className="h-8 text-[12.5px]"
                      disabled={!mergeTargetId || mergeMutation.isPending}
                      onClick={() =>
                        mergeMutation.mutate({
                          sourceId: detail.id,
                          targetId: mergeTargetId,
                        })
                      }
                    >
                      {t("people.merge")}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-8 text-[12.5px]"
                      onClick={() => setMergeOpen(false)}
                    >
                      {t("people.actions.cancel")}
                    </Button>
                  </div>
                ) : null}

                {/* Metrics Grid */}
                <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                  <div className="border-border/60 bg-card/50 rounded-xl border px-4 py-3.5">
                    <div className="text-muted-foreground text-[11.5px] uppercase tracking-wider">
                      {t("people.metrics.speakingTime")}
                    </div>
                    <div className="text-foreground mt-1 text-[20px] font-semibold tabular-nums">
                      {formatSpeechDuration(detail.totalSpeechMs)}
                    </div>
                  </div>
                  <div className="border-border/60 bg-card/50 rounded-xl border px-4 py-3.5">
                    <div className="text-muted-foreground text-[11.5px] uppercase tracking-wider">
                      {t("people.metrics.meetings")}
                    </div>
                    <div className="text-foreground mt-1 text-[20px] font-semibold tabular-nums">
                      {detail.meetingCount}
                    </div>
                    <div className="text-muted-foreground text-[12px]">
                      {t("people.metrics.confirmedAuto", {
                        confirmed: detail.confirmedCount,
                        auto: detail.autoCount,
                      })}
                    </div>
                  </div>
                  <div className="border-border/60 bg-card/50 rounded-xl border px-4 py-3.5">
                    <div className="text-muted-foreground text-[11.5px] uppercase tracking-wider">
                      {t("people.metrics.avgTalkShare")}
                    </div>
                    <div className="text-foreground mt-1 text-[20px] font-semibold tabular-nums">
                      {detail.avgSharePct !== null
                        ? `${detail.avgSharePct}%`
                        : "—"}
                    </div>
                  </div>
                  <div className="border-border/60 bg-card/50 rounded-xl border px-4 py-3.5">
                    <div className="text-muted-foreground text-[11.5px] uppercase tracking-wider">
                      {t("people.metrics.lastSeen")}
                    </div>
                    <div className="text-foreground mt-1 text-[16px] font-semibold">
                      {formatDate(detail.lastSeenAt)}
                    </div>
                    {detail.firstSeenAt ? (
                      <div className="text-muted-foreground text-[12px]">
                        {t("people.metrics.firstSeen", {
                          date: formatDate(detail.firstSeenAt),
                        })}
                      </div>
                    ) : null}
                  </div>
                </div>

                {/* Living Dossier */}
                <div className="border-border/60 bg-card/40 space-y-5 rounded-xl border p-5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <BookUser className="text-primary h-4.5 w-4.5" />
                      <h3 className="text-foreground text-[16px] font-semibold">
                        {t("people.dossier.title")}
                      </h3>
                      {detail.dossier?.generatedAt ? (
                        <span className="text-muted-foreground text-[12.5px]">
                          {t("people.dossier.updated", {
                            date: formatDate(detail.dossier.generatedAt),
                          })}
                        </span>
                      ) : null}
                    </div>
                    <Button
                      size="sm"
                      variant="outline"
                      className="h-8 text-[12.5px]"
                      disabled={refreshDossierMutation.isPending}
                      onClick={() => refreshDossierMutation.mutate(detail.id)}
                    >
                      {refreshDossierMutation.isPending ? (
                        <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Sparkles className="mr-1.5 h-3.5 w-3.5" />
                      )}
                      {detail.dossier?.generatedAt
                        ? t("people.dossier.refresh")
                        : t("people.dossier.build")}
                    </Button>
                  </div>

                  {!detail.dossier?.generatedAt ? (
                    <p className="text-muted-foreground text-[14px] leading-relaxed">
                      {t("people.dossier.emptyHint")}
                    </p>
                  ) : (
                    <div className="space-y-5">
                      {detail.dossier.roleSummary ? (
                        <p className="text-foreground/95 text-[14.5px] leading-relaxed">
                          {detail.dossier.roleSummary}
                        </p>
                      ) : null}

                      {/* Open Loops (2 columns) */}
                      {detail.dossier.openLoopsTheirs.length > 0 ||
                      detail.dossier.openLoopsYours.length > 0 ? (
                        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                          <div className="border-border/50 bg-background/40 rounded-lg border p-4">
                            <div className="text-muted-foreground mb-2.5 text-[12px] font-medium uppercase tracking-wider">
                              {t("people.dossier.theirCommitments")}
                            </div>
                            {detail.dossier.openLoopsTheirs.length === 0 ? (
                              <p className="text-muted-foreground text-[13.5px]">
                                {t("people.dossier.noneTracked")}
                              </p>
                            ) : (
                              <DossierItemList
                                items={detail.dossier.openLoopsTheirs}
                                section="openLoopsTheirs"
                                editingKey={editingDossierKey}
                                draft={dossierItemDraft}
                                isSaving={editDossierItemMutation.isPending}
                                onStartEdit={(k, text) => {
                                  setEditingDossierKey(k);
                                  setDossierItemDraft(text);
                                }}
                                onChangeDraft={setDossierItemDraft}
                                onCancelEdit={() => setEditingDossierKey(null)}
                                onSaveEdit={(section, itemId, text) =>
                                  editDossierItemMutation.mutate({
                                    id: detail.id,
                                    section,
                                    itemId,
                                    text,
                                  })
                                }
                                onDismiss={(section, itemId) =>
                                  dismissDossierItemMutation.mutate({
                                    id: detail.id,
                                    section,
                                    itemId,
                                  })
                                }
                                onOpenMeeting={(meetingId) =>
                                  navigate(
                                    `/meetings?meeting=${encodeURIComponent(meetingId)}`,
                                  )
                                }
                              />
                            )}
                          </div>

                          <div className="border-border/50 bg-background/40 rounded-lg border p-4">
                            <div className="text-muted-foreground mb-2.5 text-[12px] font-medium uppercase tracking-wider">
                              {t("people.dossier.yourCommitments")}
                            </div>
                            {detail.dossier.openLoopsYours.length === 0 ? (
                              <p className="text-muted-foreground text-[13.5px]">
                                {t("people.dossier.noneTracked")}
                              </p>
                            ) : (
                              <DossierItemList
                                items={detail.dossier.openLoopsYours}
                                section="openLoopsYours"
                                editingKey={editingDossierKey}
                                draft={dossierItemDraft}
                                isSaving={editDossierItemMutation.isPending}
                                onStartEdit={(k, text) => {
                                  setEditingDossierKey(k);
                                  setDossierItemDraft(text);
                                }}
                                onChangeDraft={setDossierItemDraft}
                                onCancelEdit={() => setEditingDossierKey(null)}
                                onSaveEdit={(section, itemId, text) =>
                                  editDossierItemMutation.mutate({
                                    id: detail.id,
                                    section,
                                    itemId,
                                    text,
                                  })
                                }
                                onDismiss={(section, itemId) =>
                                  dismissDossierItemMutation.mutate({
                                    id: detail.id,
                                    section,
                                    itemId,
                                  })
                                }
                                onOpenMeeting={(meetingId) =>
                                  navigate(
                                    `/meetings?meeting=${encodeURIComponent(meetingId)}`,
                                  )
                                }
                              />
                            )}
                          </div>
                        </div>
                      ) : null}

                      {/* Expertise & Style */}
                      <div className="grid grid-cols-1 gap-5 sm:grid-cols-2">
                        <div>
                          <div className="text-muted-foreground mb-2.5 text-[12px] font-medium uppercase tracking-wider">
                            {t("people.dossier.expertise")}
                          </div>
                          {detail.dossier.expertise.length === 0 ? (
                            <p className="text-muted-foreground text-[13.5px]">
                              {t("people.dossier.noAreasYet")}
                            </p>
                          ) : (
                            <DossierItemList
                              items={detail.dossier.expertise}
                              section="expertise"
                              editingKey={editingDossierKey}
                              draft={dossierItemDraft}
                              isSaving={editDossierItemMutation.isPending}
                              onStartEdit={(k, text) => {
                                setEditingDossierKey(k);
                                setDossierItemDraft(text);
                              }}
                              onChangeDraft={setDossierItemDraft}
                              onCancelEdit={() => setEditingDossierKey(null)}
                              onSaveEdit={(section, itemId, text) =>
                                editDossierItemMutation.mutate({
                                  id: detail.id,
                                  section,
                                  itemId,
                                  text,
                                })
                              }
                              onDismiss={(section, itemId) =>
                                dismissDossierItemMutation.mutate({
                                  id: detail.id,
                                  section,
                                  itemId,
                                })
                              }
                              onOpenMeeting={(meetingId) =>
                                navigate(
                                  `/meetings?meeting=${encodeURIComponent(meetingId)}`,
                                )
                              }
                            />
                          )}
                        </div>

                        <div>
                          <div className="text-muted-foreground mb-2.5 text-[12px] font-medium uppercase tracking-wider">
                            {t("people.dossier.style")}
                          </div>
                          {detail.meetingCount < 2 ? (
                            <p className="text-muted-foreground text-[13.5px]">
                              {t("people.dossier.styleUnlockHint")}
                            </p>
                          ) : detail.dossier.style.length === 0 ? (
                            <p className="text-muted-foreground text-[13.5px]">
                              {t("people.dossier.noPatternsYet")}
                            </p>
                          ) : (
                            <DossierItemList
                              items={detail.dossier.style}
                              section="style"
                              editingKey={editingDossierKey}
                              draft={dossierItemDraft}
                              isSaving={editDossierItemMutation.isPending}
                              onStartEdit={(k, text) => {
                                setEditingDossierKey(k);
                                setDossierItemDraft(text);
                              }}
                              onChangeDraft={setDossierItemDraft}
                              onCancelEdit={() => setEditingDossierKey(null)}
                              onSaveEdit={(section, itemId, text) =>
                                editDossierItemMutation.mutate({
                                  id: detail.id,
                                  section,
                                  itemId,
                                  text,
                                })
                              }
                              onDismiss={(section, itemId) =>
                                dismissDossierItemMutation.mutate({
                                  id: detail.id,
                                  section,
                                  itemId,
                                })
                              }
                              onOpenMeeting={(meetingId) =>
                                navigate(
                                  `/meetings?meeting=${encodeURIComponent(meetingId)}`,
                                )
                              }
                            />
                          )}
                        </div>
                      </div>
                    </div>
                  )}

                  {/* User Pinned Notes (never overwritten by AI) */}
                  <div className="border-border/50 border-t pt-4">
                    <div className="mb-2 flex items-center justify-between">
                      <span className="text-muted-foreground text-[12px] font-medium uppercase tracking-wider">
                        {t("people.dossier.pinnedNotesLabel")}
                      </span>
                      {notesDirty ? (
                        <Button
                          size="sm"
                          className="h-7 px-3 text-[12px]"
                          disabled={saveNotesMutation.isPending}
                          onClick={() =>
                            saveNotesMutation.mutate({
                              id: detail.id,
                              userNotes: notesDraft,
                            })
                          }
                        >
                          {t("people.dossier.saveNotes")}
                        </Button>
                      ) : null}
                    </div>
                    <Textarea
                      value={notesDraft}
                      onChange={(e) => {
                        setNotesDraft(e.target.value);
                        setNotesDirty(true);
                      }}
                      placeholder={t("people.dossier.notesPlaceholder")}
                      rows={2}
                      className="resize-y px-3.5 py-2.5 text-[13.5px]"
                    />
                  </div>
                </div>

                {/* Aliases / Calendar Emails */}
                <div className="border-border/60 bg-card/40 rounded-xl border p-5">
                  <div className="mb-2.5 flex items-center justify-between">
                    <div>
                      <h3 className="text-foreground text-[14.5px] font-semibold">
                        {t("people.aliases.title")}
                      </h3>
                      <p className="text-muted-foreground text-[12.5px]">
                        {t("people.aliases.desc")}
                      </p>
                    </div>
                    {!addingAlias ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        className="h-8 text-[12.5px]"
                        onClick={() => setAddingAlias(true)}
                      >
                        <Plus className="mr-1 h-3.5 w-3.5" />
                        {t("people.aliases.addButton")}
                      </Button>
                    ) : null}
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    {detail.aliases.length === 0 && !addingAlias ? (
                      <span className="text-muted-foreground text-[13px]">
                        {t("people.aliases.empty")}
                      </span>
                    ) : null}
                    {detail.aliases.map((alias) => (
                      <span
                        key={alias}
                        className="border-border/60 bg-muted/60 text-foreground inline-flex items-center gap-1.5 rounded-full border px-3 py-0.5 text-[13px]"
                      >
                        {alias}
                        <button
                          type="button"
                          className="text-muted-foreground hover:text-foreground"
                          title={t("people.aliases.removeTitle", { alias })}
                          onClick={() =>
                            patchMutation.mutate({
                              id: detail.id,
                              aliases: detail.aliases.filter(
                                (a) => a !== alias,
                              ),
                            })
                          }
                        >
                          <X className="h-3.5 w-3.5" />
                        </button>
                      </span>
                    ))}
                    {addingAlias ? (
                      <form
                        className="flex items-center gap-1.5"
                        onSubmit={(e) => {
                          e.preventDefault();
                          const trimmed = aliasDraft.trim();
                          if (!trimmed) return;
                          patchMutation.mutate({
                            id: detail.id,
                            aliases: [...detail.aliases, trimmed],
                          });
                        }}
                      >
                        <Input
                          value={aliasDraft}
                          onChange={(e) => setAliasDraft(e.target.value)}
                          placeholder={t("people.aliases.placeholder")}
                          autoFocus
                          className="h-8 w-56 text-[13px]"
                        />
                        <Button
                          size="sm"
                          type="submit"
                          className="h-8 px-3 text-[12.5px]"
                          disabled={
                            !aliasDraft.trim() || patchMutation.isPending
                          }
                        >
                          {t("people.aliases.add")}
                        </Button>
                        <Button
                          size="sm"
                          type="button"
                          variant="ghost"
                          className="h-8 px-2.5 text-[12.5px]"
                          onClick={() => {
                            setAddingAlias(false);
                            setAliasDraft("");
                          }}
                        >
                          {t("people.actions.cancel")}
                        </Button>
                      </form>
                    ) : null}
                  </div>
                </div>

                {/* Folders */}
                {detail.folders.length > 0 ? (
                  <div>
                    <h3 className="text-muted-foreground mb-2 text-[12px] font-medium uppercase tracking-wider">
                      {t("people.folders.title")}
                    </h3>
                    <div className="flex flex-wrap gap-2">
                      {detail.folders.map((f) => (
                        <span
                          key={f.id}
                          className="border-border/60 bg-card/60 text-foreground inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-[13px]"
                        >
                          <Folder className="text-muted-foreground h-3.5 w-3.5" />
                          {f.name}
                          <span className="text-muted-foreground tabular-nums">
                            ({f.meetingCount})
                          </span>
                        </span>
                      ))}
                    </div>
                  </div>
                ) : null}

                {/* Similar / Confusable Voices */}
                {detail.similarPeople.length > 0 ? (
                  <div>
                    <h3 className="text-muted-foreground mb-2 text-[12px] font-medium uppercase tracking-wider">
                      {t("people.similar.title")}
                    </h3>
                    <div className="space-y-2">
                      {detail.similarPeople.map((sp) => (
                        <div
                          key={sp.id}
                          className="border-border/60 bg-card/50 flex items-center justify-between gap-2 rounded-lg border px-4 py-2.5 text-[13.5px]"
                        >
                          <div className="flex items-center gap-2">
                            <button
                              type="button"
                              className="text-foreground font-medium hover:underline"
                              onClick={() => selectPerson(sp.id)}
                            >
                              {sp.displayName}
                            </button>
                            <span className="bg-muted text-muted-foreground rounded px-2 py-0.5 text-[12px] tabular-nums">
                              {t("people.similar.matchPct", {
                                pct: Math.round(sp.similarity * 100),
                              })}
                            </span>
                            {sp.kind === "likely_duplicate" ? (
                              <span className="text-[12px] text-[color:var(--feedback-warning)]">
                                {t("people.similar.likelyDuplicate")}
                              </span>
                            ) : null}
                          </div>
                          {sp.kind === "likely_duplicate" ? (
                            <div className="flex items-center gap-1.5">
                              <Button
                                size="sm"
                                variant="outline"
                                className="h-7.5 text-[12.5px]"
                                onClick={() =>
                                  mergeMutation.mutate({
                                    sourceId: sp.id,
                                    targetId: detail.id,
                                  })
                                }
                              >
                                <GitMerge className="mr-1 h-3 w-3" />
                                {t("people.merge")}
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                className="text-muted-foreground h-7.5 text-[12.5px]"
                                onClick={() =>
                                  dismissDuplicateMutation.mutate({
                                    sourceId: detail.id,
                                    targetId: sp.id,
                                  })
                                }
                              >
                                {t("people.review.notSamePerson")}
                              </Button>
                            </div>
                          ) : null}
                        </div>
                      ))}
                    </div>
                  </div>
                ) : null}

                {/* Meetings List */}
                <div>
                  <h3 className="text-muted-foreground mb-2 text-[12px] font-medium uppercase tracking-wider">
                    {t("people.meetings.title", {
                      count: detail.meetings.length,
                    })}
                  </h3>
                  {detail.meetings.length === 0 ? (
                    <p className="text-muted-foreground text-[13.5px]">
                      {t("people.meetings.empty")}
                    </p>
                  ) : (
                    <div className="border-border/60 divide-border/50 bg-card/40 divide-y rounded-xl border">
                      {detail.meetings.map((m) => {
                        const playKey = `mtg:${m.id}:${m.speakerLabel}`;
                        const isPlaying = player.playingKey === playKey;
                        const isLoadingClip = player.loadingKey === playKey;
                        return (
                          <div
                            key={`${m.id}-${m.speakerLabel}`}
                            className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5"
                          >
                            <div className="flex min-w-0 items-center gap-3">
                              {m.hasAudio ? (
                                <Button
                                  size="icon"
                                  variant="ghost"
                                  className="h-7.5 w-7.5 shrink-0"
                                  title={t("people.meetings.playClipTitle")}
                                  onClick={() =>
                                    void player.toggle(
                                      playKey,
                                      `/api/voiceprints/speaker-audio/${encodeURIComponent(m.id)}/${encodeURIComponent(m.speakerLabel)}`,
                                    )
                                  }
                                >
                                  {isLoadingClip ? (
                                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                  ) : isPlaying ? (
                                    <Square className="h-3 w-3 fill-current" />
                                  ) : (
                                    <Play className="h-3 w-3 fill-current" />
                                  )}
                                </Button>
                              ) : null}
                              <div className="min-w-0">
                                <button
                                  type="button"
                                  onClick={() =>
                                    navigate(
                                      `/meetings?meeting=${encodeURIComponent(m.id)}`,
                                    )
                                  }
                                  className="text-foreground group flex items-center gap-1.5 text-left text-[14px] font-medium hover:underline"
                                >
                                  <span className="truncate">{m.title}</span>
                                  <ExternalLink className="text-muted-foreground h-3.5 w-3.5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100" />
                                </button>
                                <div className="text-muted-foreground mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[12.5px]">
                                  <span>{formatDate(m.startedAt)}</span>
                                  {m.folderName ? (
                                    <>
                                      <span>·</span>
                                      <span>{m.folderName}</span>
                                    </>
                                  ) : null}
                                  <span>·</span>
                                  <span>{m.speakerLabel}</span>
                                  {m.speechMs > 0 ? (
                                    <>
                                      <span>·</span>
                                      <span>
                                        {formatSpeechDuration(m.speechMs)}
                                        {m.sharePct !== null
                                          ? ` (${m.sharePct}%)`
                                          : ""}
                                      </span>
                                    </>
                                  ) : null}
                                </div>
                              </div>
                            </div>

                            <div className="flex shrink-0 items-center gap-1.5">
                              {editingMeetingKey === playKey ? (
                                <form
                                  className="flex items-center gap-1.5"
                                  onSubmit={(e) => {
                                    e.preventDefault();
                                    const trimmed = meetingDraft.trim();
                                    if (!trimmed) return;
                                    confirmSpeakerMutation.mutate({
                                      meetingId: m.id,
                                      speakerLabel: m.speakerLabel,
                                      displayName: trimmed,
                                    });
                                  }}
                                >
                                  <Input
                                    list="people-known-names"
                                    value={meetingDraft}
                                    onChange={(e) =>
                                      setMeetingDraft(e.target.value)
                                    }
                                    onKeyDown={(e) => {
                                      if (e.key === "Escape") {
                                        setEditingMeetingKey(null);
                                      }
                                    }}
                                    placeholder={t(
                                      "people.review.correctPersonPlaceholder",
                                    )}
                                    autoFocus
                                    className="h-7.5 w-44 text-[12.5px]"
                                  />
                                  <Button
                                    size="sm"
                                    type="submit"
                                    className="h-7.5 px-2.5 text-[12px]"
                                    disabled={
                                      !meetingDraft.trim() ||
                                      confirmSpeakerMutation.isPending
                                    }
                                  >
                                    {t("people.save")}
                                  </Button>
                                  <Button
                                    size="icon"
                                    type="button"
                                    variant="ghost"
                                    className="h-7.5 w-7.5"
                                    onClick={() => setEditingMeetingKey(null)}
                                  >
                                    <X className="h-3.5 w-3.5" />
                                  </Button>
                                </form>
                              ) : (
                                <>
                                  {m.status === "confirmed" ? (
                                    <span className="rounded-full bg-[var(--feedback-success-tint)] px-2.5 py-0.5 text-[12px] font-medium text-[color:var(--feedback-success)]">
                                      {t("people.meetings.statusConfirmed")}
                                    </span>
                                  ) : m.status === "auto" ? (
                                    <span className="rounded-full bg-[var(--accent-passive-tint)] px-2.5 py-0.5 text-[12px] font-medium text-[color:var(--accent-passive-ink)]">
                                      {m.source === "calendar_1on1"
                                        ? t(
                                            "people.meetings.statusCalendar1on1",
                                          )
                                        : m.confidence !== null
                                          ? t("people.meetings.statusAutoPct", {
                                              pct: Math.round(
                                                m.confidence * 100,
                                              ),
                                            })
                                          : t("people.meetings.statusAuto")}
                                    </span>
                                  ) : (
                                    <span className="rounded-full bg-[var(--feedback-warning-tint)] px-2.5 py-0.5 text-[12px] font-medium text-[color:var(--feedback-warning)]">
                                      {m.confidence !== null
                                        ? t(
                                            "people.meetings.statusSuggestedPct",
                                            {
                                              pct: Math.round(
                                                m.confidence * 100,
                                              ),
                                            },
                                          )
                                        : t("people.meetings.statusSuggested")}
                                    </span>
                                  )}
                                  {m.status !== "confirmed" ? (
                                    <Button
                                      size="sm"
                                      variant="secondary"
                                      className="h-7 px-2.5 text-[12px]"
                                      disabled={
                                        confirmSpeakerMutation.isPending
                                      }
                                      onClick={() =>
                                        confirmSpeakerMutation.mutate({
                                          meetingId: m.id,
                                          speakerLabel: m.speakerLabel,
                                          displayName: detail.displayName,
                                        })
                                      }
                                    >
                                      {t("people.review.confirm")}
                                    </Button>
                                  ) : null}
                                  <Button
                                    size="icon"
                                    variant="ghost"
                                    className="text-muted-foreground hover:text-foreground h-7 w-7"
                                    title={t("people.review.changeTitle")}
                                    onClick={() => {
                                      setEditingMeetingKey(playKey);
                                      setMeetingDraft("");
                                    }}
                                  >
                                    <Pencil className="h-3.5 w-3.5" />
                                  </Button>
                                  <Button
                                    size="icon"
                                    variant="ghost"
                                    className="text-muted-foreground hover:text-destructive h-7 w-7"
                                    title={t("people.noise.tooltip")}
                                    disabled={markNoiseMutation.isPending}
                                    onClick={() =>
                                      markNoiseMutation.mutate([
                                        {
                                          meetingId: m.id,
                                          speakerLabel: m.speakerLabel,
                                        },
                                      ])
                                    }
                                  >
                                    <VolumeX className="h-3.5 w-3.5" />
                                  </Button>
                                  <Button
                                    size="icon"
                                    variant="ghost"
                                    className="text-muted-foreground hover:text-destructive h-7 w-7"
                                    title={t("people.meetings.notThisPerson")}
                                    disabled={unassignSpeakerMutation.isPending}
                                    onClick={() =>
                                      unassignSpeakerMutation.mutate({
                                        meetingId: m.id,
                                        speakerLabel: m.speakerLabel,
                                        voiceprintId: detail.id,
                                      })
                                    }
                                  >
                                    <X className="h-3.5 w-3.5" />
                                  </Button>
                                </>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
