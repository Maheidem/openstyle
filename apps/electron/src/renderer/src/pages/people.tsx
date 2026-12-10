import { SETTINGS_KEYS } from "@shared/settings-keys";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  BookUser,
  Check,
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
  Users,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router";
import { Button } from "../components/ui/button";
import { Input } from "../components/ui/input";
import { Switch } from "../components/ui/switch";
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

function strengthMeta(s: VoiceprintStrength): {
  label: string;
  dotClass: string;
  badgeClass: string;
} {
  if (s === "strong") {
    return {
      label: "Strong",
      dotClass: "bg-emerald-500",
      badgeClass:
        "bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/20",
    };
  }
  if (s === "good") {
    return {
      label: "Good",
      dotClass: "bg-amber-500",
      badgeClass:
        "bg-amber-500/12 text-amber-700 dark:text-amber-300 border-amber-500/20",
    };
  }
  return {
    label: "Weak",
    dotClass: "bg-muted-foreground/50",
    badgeClass: "bg-muted text-muted-foreground border-border/60",
  };
}

// ---------------------------------------------------------------------------
// Audio Clip Player Hook (authenticated fetch -> Blob URL -> HTMLAudioElement)
// ---------------------------------------------------------------------------

function useAudioPreview() {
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
          setAudioError(
            "Audio clip unavailable (recording may have been cleaned up).",
          );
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
          setAudioError("Could not play audio clip.");
          stop();
        };
        setLoadingKey(null);
        setPlayingKey(key);
        await audio.play();
      } catch {
        setAudioError("Failed to load audio sample.");
        stop();
      }
    },
    [loadingKey, playingKey, stop],
  );

  return { playingKey, loadingKey, audioError, toggle, stop };
}

// ---------------------------------------------------------------------------
// Main Page
// ---------------------------------------------------------------------------

export default function PeoplePage(): React.JSX.Element {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const player = useAudioPreview();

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
          text: `Scan complete: ${scanStatus.indexedMeetings} meetings indexed, ${scanStatus.enrolledVoiceprints} voiceprints learned, ${scanStatus.autoMatchedSpeakers} auto-matched, ${scanStatus.suggestedSpeakers} suggested.`,
        });
      }
    }
    prevScanStatusRef.current = cur;
  }, [scanStatus, queryClient, selectedId]);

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
  }, [detail?.dossier?.userNotes]);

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
      setBanner({ tone: "ok", text: "Living dossier updated." });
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
  };

  // --- Mutations ---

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
        text: `Checked ${r.scannedMeetings} meetings: ${r.autoAppliedCount} auto-matched, ${r.suggestedCount} suggested.`,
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
      setBanner({ tone: "ok", text: "Voiceprints merged." });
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
    },
    onSuccess: () => refreshAll(),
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
        text: `Named "${body.displayName}" across ${body.appearances.length} meetings and saved voiceprint.`,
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

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {/* Top header */}
      <div className="border-border/50 flex shrink-0 flex-wrap items-center justify-between gap-3 border-b px-6 py-4">
        <div>
          <h1 className="text-foreground text-[22px] font-semibold tracking-tight">
            People
          </h1>
          <p className="text-muted-foreground text-[12.5px]">
            Local voiceprints, speaker metrics, and cross-meeting matching.
            Everything stays private on your Mac.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="border-border/60 bg-card/50 mr-1 flex items-center gap-2 rounded-lg border px-2.5 py-1 text-[12px]">
            <span className="text-muted-foreground">Auto profiles</span>
            <Switch
              checked={autoProfilesEnabled}
              onCheckedChange={(on) => toggleAutoProfilesMutation.mutate(on)}
              aria-label="Automatically update living person profiles"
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
              Cancel scan
            </Button>
          ) : (
            <Button
              size="sm"
              variant="outline"
              onClick={() => scanMutation.mutate()}
              disabled={scanMutation.isPending}
              title="Extract voiceprints from older meetings and match unnamed speakers"
            >
              <Sparkles className="mr-1.5 h-3.5 w-3.5" />
              Scan library
              {unindexedCount > 0 ? (
                <span className="bg-primary/15 text-primary ml-1.5 rounded-full px-1.5 py-0.2 text-[10.5px] font-medium tabular-nums">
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
              title="Re-run voiceprint matching across unnamed speakers"
            >
              <RefreshCw
                className={cn(
                  "mr-1.5 h-3.5 w-3.5",
                  matchAllMutation.isPending && "animate-spin",
                )}
              />
              Match unnamed
            </Button>
          ) : null}

          {voiceprints.length > 0 ? (
            confirmClearAll ? (
              <div className="flex items-center gap-1.5">
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={clearAllMutation.isPending}
                  onClick={() => clearAllMutation.mutate()}
                >
                  Confirm clear
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => setConfirmClearAll(false)}
                >
                  Cancel
                </Button>
              </div>
            ) : (
              <Button
                size="sm"
                variant="ghost"
                className="text-muted-foreground hover:text-destructive"
                onClick={() => setConfirmClearAll(true)}
              >
                Clear all
              </Button>
            )
          ) : null}
        </div>
      </div>

      {/* Live Scan Progress Bar */}
      {isScanning && scanStatus ? (
        <div className="border-border/50 bg-primary/5 flex shrink-0 items-center justify-between gap-4 border-b px-6 py-2.5 text-[12.5px]">
          <div className="flex min-w-0 items-center gap-2.5">
            <Loader2 className="text-primary h-4 w-4 shrink-0 animate-spin" />
            <span className="text-foreground truncate font-medium">
              {scanStatus.phase === "indexing"
                ? `Indexing ${scanStatus.processedMeetings}/${scanStatus.totalMeetings} meetings${scanStatus.currentMeetingTitle ? ` · ${scanStatus.currentMeetingTitle}` : ""}`
                : scanStatus.phase === "enrolling"
                  ? "Learning voiceprints from confirmed speakers…"
                  : "Matching unnamed speakers across meetings…"}
            </span>
          </div>
          <span className="text-muted-foreground shrink-0 text-[11.5px] tabular-nums">
            {scanStatus.indexedMeetings} indexed ·{" "}
            {scanStatus.enrolledVoiceprints} learned
          </span>
        </div>
      ) : null}

      {/* Feedback / Audio Error Banner */}
      {banner || player.audioError ? (
        <div
          className={cn(
            "flex shrink-0 items-center justify-between gap-3 border-b px-6 py-2 text-[12.5px]",
            banner?.tone === "error" || player.audioError
              ? "border-destructive/30 bg-destructive/10 text-destructive"
              : "border-emerald-500/25 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300",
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

      {/* Smart Action Strips: Duplicates / Suggestions / Recurring Unknowns */}
      {duplicatePairs.length > 0 ||
      pendingSuggestions.length > 0 ||
      recurringUnknowns.length > 0 ? (
        <div className="border-border/50 bg-muted/20 max-h-[220px] shrink-0 space-y-2 overflow-y-auto border-b px-6 py-3">
          {/* Possible Duplicates */}
          {duplicatePairs.map((pair) => (
            <div
              key={`${pair.sourceId}-${pair.targetId}`}
              className="border-amber-500/25 bg-amber-500/8 flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-2 text-[12.5px]"
            >
              <div className="flex items-center gap-2">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-500" />
                <span>
                  <strong className="text-foreground">{pair.sourceName}</strong>{" "}
                  and{" "}
                  <strong className="text-foreground">{pair.targetName}</strong>{" "}
                  sound{" "}
                  <span className="font-medium tabular-nums">
                    {Math.round(pair.similarity * 100)}%
                  </span>{" "}
                  alike — possible duplicate.
                </span>
              </div>
              <Button
                size="sm"
                variant="outline"
                className="h-7 text-[12px]"
                disabled={mergeMutation.isPending}
                onClick={() =>
                  mergeMutation.mutate({
                    sourceId: pair.targetId,
                    targetId: pair.sourceId,
                  })
                }
              >
                <GitMerge className="mr-1.5 h-3 w-3" />
                Merge into {pair.sourceName}
              </Button>
            </div>
          ))}

          {/* Pending Suggestions Queue */}
          {pendingSuggestions.length > 0 ? (
            <div className="border-border/60 bg-card/60 rounded-lg border px-3 py-2">
              <div className="text-muted-foreground mb-1.5 text-[11px] font-medium uppercase tracking-wider">
                Suggested matches waiting ({pendingSuggestions.length})
              </div>
              <div className="space-y-1.5">
                {pendingSuggestions.slice(0, 5).map((s) => {
                  const playKey = `sug:${s.meetingId}:${s.speakerLabel}`;
                  const isPlaying = player.playingKey === playKey;
                  const isLoadingClip = player.loadingKey === playKey;
                  return (
                    <div
                      key={playKey}
                      className="flex flex-wrap items-center justify-between gap-2 text-[12.5px]"
                    >
                      <div className="flex min-w-0 items-center gap-2">
                        {s.hasAudio ? (
                          <Button
                            size="icon"
                            variant="ghost"
                            className="h-6 w-6 shrink-0"
                            title="Listen to sample"
                            onClick={() =>
                              void player.toggle(
                                playKey,
                                `/api/voiceprints/speaker-audio/${encodeURIComponent(s.meetingId)}/${encodeURIComponent(s.speakerLabel)}`,
                              )
                            }
                          >
                            {isLoadingClip ? (
                              <Loader2 className="h-3 w-3 animate-spin" />
                            ) : isPlaying ? (
                              <Square className="h-3 w-3 fill-current" />
                            ) : (
                              <Play className="h-3 w-3 fill-current" />
                            )}
                          </Button>
                        ) : null}
                        <span className="text-muted-foreground shrink-0 text-[11.5px]">
                          {s.speakerLabel}
                        </span>
                        <span className="text-muted-foreground">→</span>
                        <strong className="text-foreground truncate">
                          {s.suggestedName}
                        </strong>
                        {s.confidence !== null ? (
                          <span className="bg-muted text-muted-foreground rounded px-1.5 py-0.5 text-[10.5px] tabular-nums">
                            {Math.round(s.confidence * 100)}%
                          </span>
                        ) : null}
                        <span className="text-muted-foreground truncate text-[11.5px]">
                          in {s.meetingTitle}
                          {s.folderName ? ` · ${s.folderName}` : ""}
                        </span>
                      </div>
                      <div className="flex shrink-0 items-center gap-1">
                        <Button
                          size="sm"
                          variant="secondary"
                          className="h-6 px-2 text-[11.5px]"
                          disabled={confirmSpeakerMutation.isPending}
                          onClick={() =>
                            confirmSpeakerMutation.mutate({
                              meetingId: s.meetingId,
                              speakerLabel: s.speakerLabel,
                              displayName: s.suggestedName,
                            })
                          }
                        >
                          <Check className="mr-1 h-3 w-3" />
                          Confirm
                        </Button>
                        <Button
                          size="icon"
                          variant="ghost"
                          className="text-muted-foreground h-6 w-6"
                          title="Dismiss suggestion"
                          onClick={() =>
                            dismissSuggestionMutation.mutate({
                              meetingId: s.meetingId,
                              speakerLabel: s.speakerLabel,
                            })
                          }
                        >
                          <X className="h-3 w-3" />
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : null}

          {/* Recurring Unknown Voices */}
          {recurringUnknowns.length > 0 ? (
            <div className="border-border/60 bg-card/60 rounded-lg border px-3 py-2">
              <div className="text-muted-foreground mb-1.5 text-[11px] font-medium uppercase tracking-wider">
                Recurring unnamed voices ({recurringUnknowns.length})
              </div>
              <div className="space-y-2">
                {recurringUnknowns.slice(0, 4).map((cluster) => {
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
                      className="flex flex-wrap items-center justify-between gap-2 text-[12.5px]"
                    >
                      <div className="flex min-w-0 items-center gap-2">
                        {firstWithAudio ? (
                          <Button
                            size="icon"
                            variant="outline"
                            className="h-7 w-7 shrink-0"
                            title="Listen to this voice"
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
                          <span className="text-foreground font-medium">
                            Unknown voice · {cluster.meetingCount} meetings
                          </span>
                          <span className="text-muted-foreground ml-2 text-[11.5px]">
                            {formatSpeechDuration(cluster.totalSpeechMs)}
                            {cluster.folderNames.length > 0
                              ? ` · ${cluster.folderNames.join(", ")}`
                              : ""}
                          </span>
                        </div>
                      </div>
                      <form
                        className="flex shrink-0 items-center gap-1.5"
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
                          value={draft}
                          onChange={(e) =>
                            setClusterNames((prev) => ({
                              ...prev,
                              [cluster.clusterId]: e.target.value,
                            }))
                          }
                          placeholder="Who is this?"
                          className="h-7 w-40 text-[12px]"
                        />
                        <Button
                          size="sm"
                          type="submit"
                          className="h-7 px-2.5 text-[12px]"
                          disabled={
                            !draft.trim() || assignClusterMutation.isPending
                          }
                        >
                          Name all {cluster.meetingCount}
                        </Button>
                      </form>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : null}
        </div>
      ) : null}

      {/* Master-Detail Body */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {/* Left Rail: People List */}
        <div className="border-border/50 flex w-[300px] shrink-0 flex-col border-r">
          <div className="border-border/40 border-b p-3">
            <div className="relative">
              <Search className="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2" />
              <Input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Search people, emails, folders…"
                className="h-8 pl-8 text-[12.5px]"
              />
            </div>
          </div>

          <div className="flex-1 overflow-y-auto p-2">
            {isLoading ? (
              <div className="text-muted-foreground px-3 py-8 text-center text-[12.5px]">
                Loading voiceprints…
              </div>
            ) : filtered.length === 0 ? (
              <div className="px-3 py-10 text-center">
                <Users className="text-muted-foreground/50 mx-auto mb-2.5 h-7 w-7" />
                <p className="text-foreground text-[13px] font-medium">
                  {voiceprints.length === 0
                    ? "No voiceprints yet"
                    : "No matching people"}
                </p>
                <p className="text-muted-foreground mt-1 text-[12px]">
                  {voiceprints.length === 0
                    ? unindexedCount > 0
                      ? `Click "Scan library" to learn voices from your ${unindexedCount} existing meetings.`
                      : "Confirm a speaker's name in any meeting to start learning their voice."
                    : "Try a different search term."}
                </p>
              </div>
            ) : (
              <div className="space-y-0.5">
                {filtered.map((vp) => {
                  const active = vp.id === selectedId;
                  const sm = strengthMeta(vp.strength);
                  return (
                    <button
                      key={vp.id}
                      type="button"
                      onClick={() => selectPerson(vp.id)}
                      className={cn(
                        "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors",
                        active
                          ? "bg-accent text-accent-foreground"
                          : "hover:bg-muted/50 text-foreground",
                      )}
                    >
                      <div className="bg-muted text-foreground/80 relative flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-[11px] font-semibold">
                        {initials(vp.displayName)}
                        <span
                          title={`Voiceprint strength: ${sm.label}`}
                          className={cn(
                            "ring-background absolute -right-0.5 -bottom-0.5 h-2.5 w-2.5 rounded-full ring-2",
                            sm.dotClass,
                          )}
                        />
                      </div>
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-[13px] font-medium">
                          {vp.displayName}
                        </div>
                        <div className="text-muted-foreground flex items-center gap-1.5 truncate text-[11px]">
                          <span>
                            {vp.meetingCount}{" "}
                            {vp.meetingCount === 1 ? "meeting" : "meetings"}
                          </span>
                          <span>·</span>
                          <span>{formatSpeechDuration(vp.totalSpeechMs)}</span>
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        </div>

        {/* Right Pane: Person Detail */}
        <div className="flex-1 overflow-y-auto px-7 py-6">
          {!selectedId ? (
            <div className="text-muted-foreground flex h-full flex-col items-center justify-center text-center text-[13px]">
              <Users className="mb-3 h-8 w-8 opacity-40" />
              <p>
                Select a person to inspect their voiceprint, audio sample, and
                meetings.
              </p>
            </div>
          ) : detailLoading || !detail ? (
            <div className="text-muted-foreground py-12 text-center text-[13px]">
              Loading details…
            </div>
          ) : (
            <div className="mx-auto max-w-3xl space-y-6">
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
                          className="h-8 w-64 text-[14px]"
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
                        <h2 className="text-foreground truncate text-[20px] font-semibold tracking-tight">
                          {detail.displayName}
                        </h2>
                        <Button
                          size="icon"
                          variant="ghost"
                          className="text-muted-foreground h-7 w-7"
                          title="Rename"
                          onClick={() => {
                            setNameDraft(detail.displayName);
                            setEditingName(true);
                          }}
                        >
                          <Pencil className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    )}
                    <div className="mt-1 flex flex-wrap items-center gap-2 text-[12px]">
                      <span
                        className={cn(
                          "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-medium",
                          strengthMeta(detail.strength).badgeClass,
                        )}
                      >
                        <Mic className="h-3 w-3" />
                        {strengthMeta(detail.strength).label} voiceprint
                      </span>
                      <span className="text-muted-foreground">
                        {detail.sampleCount}{" "}
                        {detail.sampleCount === 1 ? "sample" : "samples"} ·
                        Updated {formatDate(detail.updatedAt)}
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
                        ? "Stop"
                        : "Listen to voice"}
                    </Button>
                  ) : null}

                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() =>
                      navigate(
                        `/ask?q=${encodeURIComponent(`What have we discussed with ${detail.displayName} recently, and what are any open action items?`)}`,
                      )
                    }
                  >
                    <MessageSquareText className="mr-1.5 h-3.5 w-3.5" />
                    Ask about {detail.displayName.split(/[\s@]/)[0]}
                  </Button>

                  {voiceprints.length > 1 ? (
                    <Button
                      size="icon"
                      variant="outline"
                      className="h-8 w-8"
                      title="Merge into another person"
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
                        className="h-8 text-[12px]"
                        disabled={deleteMutation.isPending}
                        onClick={() => deleteMutation.mutate(detail.id)}
                      >
                        Delete
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        className="h-8 text-[12px]"
                        onClick={() => setConfirmDelete(false)}
                      >
                        Cancel
                      </Button>
                    </div>
                  ) : (
                    <Button
                      size="icon"
                      variant="ghost"
                      className="text-muted-foreground hover:text-destructive h-8 w-8"
                      title="Delete voiceprint"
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
                <div className="border-border/60 bg-muted/30 flex flex-wrap items-center gap-2 rounded-lg border px-3.5 py-2.5 text-[12.5px]">
                  <span className="text-muted-foreground">
                    Merge <strong>{detail.displayName}</strong> into:
                  </span>
                  <select
                    value={mergeTargetId}
                    onChange={(e) => setMergeTargetId(e.target.value)}
                    className="border-border bg-background text-foreground h-7 rounded-md border px-2 text-[12.5px]"
                  >
                    {voiceprints
                      .filter((v) => v.id !== detail.id)
                      .map((v) => (
                        <option key={v.id} value={v.id}>
                          {v.displayName}
                        </option>
                      ))}
                  </select>
                  <Button
                    size="sm"
                    className="h-7 text-[12px]"
                    disabled={!mergeTargetId || mergeMutation.isPending}
                    onClick={() =>
                      mergeMutation.mutate({
                        sourceId: detail.id,
                        targetId: mergeTargetId,
                      })
                    }
                  >
                    Merge
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-7 text-[12px]"
                    onClick={() => setMergeOpen(false)}
                  >
                    Cancel
                  </Button>
                </div>
              ) : null}

              {/* Metrics Grid */}
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                <div className="border-border/60 bg-card/50 rounded-xl border px-3.5 py-3">
                  <div className="text-muted-foreground text-[11px] uppercase tracking-wider">
                    Speaking time
                  </div>
                  <div className="text-foreground mt-1 text-[18px] font-semibold tabular-nums">
                    {formatSpeechDuration(detail.totalSpeechMs)}
                  </div>
                </div>
                <div className="border-border/60 bg-card/50 rounded-xl border px-3.5 py-3">
                  <div className="text-muted-foreground text-[11px] uppercase tracking-wider">
                    Meetings
                  </div>
                  <div className="text-foreground mt-1 text-[18px] font-semibold tabular-nums">
                    {detail.meetingCount}
                  </div>
                  <div className="text-muted-foreground text-[11px]">
                    {detail.confirmedCount} confirmed · {detail.autoCount} auto
                  </div>
                </div>
                <div className="border-border/60 bg-card/50 rounded-xl border px-3.5 py-3">
                  <div className="text-muted-foreground text-[11px] uppercase tracking-wider">
                    Avg talk share
                  </div>
                  <div className="text-foreground mt-1 text-[18px] font-semibold tabular-nums">
                    {detail.avgSharePct !== null
                      ? `${detail.avgSharePct}%`
                      : "—"}
                  </div>
                </div>
                <div className="border-border/60 bg-card/50 rounded-xl border px-3.5 py-3">
                  <div className="text-muted-foreground text-[11px] uppercase tracking-wider">
                    Last seen
                  </div>
                  <div className="text-foreground mt-1 text-[14px] font-semibold">
                    {formatDate(detail.lastSeenAt)}
                  </div>
                  {detail.firstSeenAt ? (
                    <div className="text-muted-foreground text-[11px]">
                      First: {formatDate(detail.firstSeenAt)}
                    </div>
                  ) : null}
                </div>
              </div>

              {/* Living Dossier */}
              <div className="border-border/60 bg-card/40 space-y-4 rounded-xl border p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <BookUser className="text-primary h-4 w-4" />
                    <h3 className="text-foreground text-[14px] font-semibold">
                      Living dossier
                    </h3>
                    {detail.dossier?.generatedAt ? (
                      <span className="text-muted-foreground text-[11.5px]">
                        · Updated {formatDate(detail.dossier.generatedAt)}
                      </span>
                    ) : null}
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    className="h-7 text-[12px]"
                    disabled={refreshDossierMutation.isPending}
                    onClick={() => refreshDossierMutation.mutate(detail.id)}
                  >
                    {refreshDossierMutation.isPending ? (
                      <Loader2 className="mr-1.5 h-3 w-3 animate-spin" />
                    ) : (
                      <Sparkles className="mr-1.5 h-3 w-3" />
                    )}
                    {detail.dossier?.generatedAt
                      ? "Refresh dossier"
                      : "Build dossier"}
                  </Button>
                </div>

                {!detail.dossier?.generatedAt ? (
                  <p className="text-muted-foreground text-[12.5px]">
                    No profile generated yet. Click{" "}
                    <strong className="text-foreground">Build dossier</strong>{" "}
                    (or wait for the next summarized meeting) to distill role,
                    expertise, style, and open loops from their meetings.
                  </p>
                ) : (
                  <div className="space-y-4">
                    {detail.dossier.roleSummary ? (
                      <p className="text-foreground/90 text-[13px] leading-relaxed">
                        {detail.dossier.roleSummary}
                      </p>
                    ) : null}

                    {/* Open Loops (2 columns) */}
                    {detail.dossier.openLoopsTheirs.length > 0 ||
                    detail.dossier.openLoopsYours.length > 0 ? (
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div className="border-border/50 bg-background/40 rounded-lg border p-3">
                          <div className="text-muted-foreground mb-1.5 text-[11px] font-medium uppercase tracking-wider">
                            Their commitments
                          </div>
                          {detail.dossier.openLoopsTheirs.length === 0 ? (
                            <p className="text-muted-foreground text-[12px]">
                              None tracked.
                            </p>
                          ) : (
                            <ul className="space-y-1.5">
                              {detail.dossier.openLoopsTheirs.map((item) => (
                                <li
                                  key={item.id}
                                  className="group flex items-start justify-between gap-2 text-[12.5px]"
                                >
                                  <div className="min-w-0">
                                    <span className="text-foreground">
                                      {item.text}
                                    </span>
                                    {item.citations.length > 0 ? (
                                      <div className="mt-0.5 flex flex-wrap gap-1">
                                        {item.citations.map((c) => (
                                          <button
                                            key={c.meetingId}
                                            type="button"
                                            onClick={() =>
                                              navigate(
                                                `/meetings?id=${encodeURIComponent(c.meetingId)}`,
                                              )
                                            }
                                            className="bg-muted text-muted-foreground hover:text-foreground rounded px-1.5 py-0.5 text-[10.5px] transition-colors"
                                          >
                                            {c.title}
                                          </button>
                                        ))}
                                      </div>
                                    ) : null}
                                  </div>
                                  <button
                                    type="button"
                                    title="Dismiss item"
                                    className="text-muted-foreground hover:text-foreground mt-0.5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100"
                                    onClick={() =>
                                      dismissDossierItemMutation.mutate({
                                        id: detail.id,
                                        section: "openLoopsTheirs",
                                        itemId: item.id,
                                      })
                                    }
                                  >
                                    <X className="h-3 w-3" />
                                  </button>
                                </li>
                              ))}
                            </ul>
                          )}
                        </div>

                        <div className="border-border/50 bg-background/40 rounded-lg border p-3">
                          <div className="text-muted-foreground mb-1.5 text-[11px] font-medium uppercase tracking-wider">
                            Your commitments to them
                          </div>
                          {detail.dossier.openLoopsYours.length === 0 ? (
                            <p className="text-muted-foreground text-[12px]">
                              None tracked.
                            </p>
                          ) : (
                            <ul className="space-y-1.5">
                              {detail.dossier.openLoopsYours.map((item) => (
                                <li
                                  key={item.id}
                                  className="group flex items-start justify-between gap-2 text-[12.5px]"
                                >
                                  <div className="min-w-0">
                                    <span className="text-foreground">
                                      {item.text}
                                    </span>
                                    {item.citations.length > 0 ? (
                                      <div className="mt-0.5 flex flex-wrap gap-1">
                                        {item.citations.map((c) => (
                                          <button
                                            key={c.meetingId}
                                            type="button"
                                            onClick={() =>
                                              navigate(
                                                `/meetings?id=${encodeURIComponent(c.meetingId)}`,
                                              )
                                            }
                                            className="bg-muted text-muted-foreground hover:text-foreground rounded px-1.5 py-0.5 text-[10.5px] transition-colors"
                                          >
                                            {c.title}
                                          </button>
                                        ))}
                                      </div>
                                    ) : null}
                                  </div>
                                  <button
                                    type="button"
                                    title="Dismiss item"
                                    className="text-muted-foreground hover:text-foreground mt-0.5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100"
                                    onClick={() =>
                                      dismissDossierItemMutation.mutate({
                                        id: detail.id,
                                        section: "openLoopsYours",
                                        itemId: item.id,
                                      })
                                    }
                                  >
                                    <X className="h-3 w-3" />
                                  </button>
                                </li>
                              ))}
                            </ul>
                          )}
                        </div>
                      </div>
                    ) : null}

                    {/* Expertise & Style */}
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      <div>
                        <div className="text-muted-foreground mb-1.5 text-[11px] font-medium uppercase tracking-wider">
                          Expertise & ownership
                        </div>
                        {detail.dossier.expertise.length === 0 ? (
                          <p className="text-muted-foreground text-[12px]">
                            No areas captured yet.
                          </p>
                        ) : (
                          <ul className="space-y-1.5">
                            {detail.dossier.expertise.map((item) => (
                              <li
                                key={item.id}
                                className="group flex items-start justify-between gap-2 text-[12.5px]"
                              >
                                <div className="min-w-0">
                                  <span className="text-foreground">
                                    {item.text}
                                  </span>
                                  {item.citations.length > 0 ? (
                                    <div className="mt-0.5 flex flex-wrap gap-1">
                                      {item.citations.map((c) => (
                                        <button
                                          key={c.meetingId}
                                          type="button"
                                          onClick={() =>
                                            navigate(
                                              `/meetings?id=${encodeURIComponent(c.meetingId)}`,
                                            )
                                          }
                                          className="bg-muted text-muted-foreground hover:text-foreground rounded px-1.5 py-0.5 text-[10.5px] transition-colors"
                                        >
                                          {c.title}
                                        </button>
                                      ))}
                                    </div>
                                  ) : null}
                                </div>
                                <button
                                  type="button"
                                  title="Dismiss item"
                                  className="text-muted-foreground hover:text-foreground mt-0.5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100"
                                  onClick={() =>
                                    dismissDossierItemMutation.mutate({
                                      id: detail.id,
                                      section: "expertise",
                                      itemId: item.id,
                                    })
                                  }
                                >
                                  <X className="h-3 w-3" />
                                </button>
                              </li>
                            ))}
                          </ul>
                        )}
                      </div>

                      <div>
                        <div className="text-muted-foreground mb-1.5 text-[11px] font-medium uppercase tracking-wider">
                          Style & preferences
                        </div>
                        {detail.meetingCount < 2 ? (
                          <p className="text-muted-foreground text-[12px]">
                            Unlocks automatically after 2+ meetings (avoids
                            guessing from a single call).
                          </p>
                        ) : detail.dossier.style.length === 0 ? (
                          <p className="text-muted-foreground text-[12px]">
                            No recurring patterns yet.
                          </p>
                        ) : (
                          <ul className="space-y-1.5">
                            {detail.dossier.style.map((item) => (
                              <li
                                key={item.id}
                                className="group flex items-start justify-between gap-2 text-[12.5px]"
                              >
                                <div className="min-w-0">
                                  <span className="text-foreground">
                                    {item.text}
                                  </span>
                                  {item.citations.length > 0 ? (
                                    <div className="mt-0.5 flex flex-wrap gap-1">
                                      {item.citations.map((c) => (
                                        <button
                                          key={c.meetingId}
                                          type="button"
                                          onClick={() =>
                                            navigate(
                                              `/meetings?id=${encodeURIComponent(c.meetingId)}`,
                                            )
                                          }
                                          className="bg-muted text-muted-foreground hover:text-foreground rounded px-1.5 py-0.5 text-[10.5px] transition-colors"
                                        >
                                          {c.title}
                                        </button>
                                      ))}
                                    </div>
                                  ) : null}
                                </div>
                                <button
                                  type="button"
                                  title="Dismiss item"
                                  className="text-muted-foreground hover:text-foreground mt-0.5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100"
                                  onClick={() =>
                                    dismissDossierItemMutation.mutate({
                                      id: detail.id,
                                      section: "style",
                                      itemId: item.id,
                                    })
                                  }
                                >
                                  <X className="h-3 w-3" />
                                </button>
                              </li>
                            ))}
                          </ul>
                        )}
                      </div>
                    </div>
                  </div>
                )}

                {/* User Pinned Notes (never overwritten by AI) */}
                <div className="border-border/50 border-t pt-3">
                  <div className="mb-1.5 flex items-center justify-between">
                    <span className="text-muted-foreground text-[11px] font-medium uppercase tracking-wider">
                      Your pinned notes (never overwritten by AI)
                    </span>
                    {notesDirty ? (
                      <Button
                        size="sm"
                        className="h-6 px-2.5 text-[11.5px]"
                        disabled={saveNotesMutation.isPending}
                        onClick={() =>
                          saveNotesMutation.mutate({
                            id: detail.id,
                            userNotes: notesDraft,
                          })
                        }
                      >
                        Save notes
                      </Button>
                    ) : null}
                  </div>
                  <textarea
                    value={notesDraft}
                    onChange={(e) => {
                      setNotesDraft(e.target.value);
                      setNotesDirty(true);
                    }}
                    placeholder="Add personal context, timezone, preferences…"
                    rows={2}
                    className="border-border/60 bg-background/60 text-foreground placeholder:text-muted-foreground/70 w-full resize-y rounded-lg border px-3 py-2 text-[12.5px] focus:outline-none"
                  />
                </div>
              </div>

              {/* Aliases / Calendar Emails */}
              <div className="border-border/60 bg-card/40 rounded-xl border p-4">
                <div className="mb-2 flex items-center justify-between">
                  <div>
                    <h3 className="text-foreground text-[13px] font-semibold">
                      Aliases & calendar emails
                    </h3>
                    <p className="text-muted-foreground text-[11.5px]">
                      Link emails or nicknames so Calendar invites automatically
                      boost matching for this person.
                    </p>
                  </div>
                  {!addingAlias ? (
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-7 text-[12px]"
                      onClick={() => setAddingAlias(true)}
                    >
                      <Plus className="mr-1 h-3.5 w-3.5" />
                      Add alias
                    </Button>
                  ) : null}
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  {detail.aliases.length === 0 && !addingAlias ? (
                    <span className="text-muted-foreground text-[12px]">
                      No aliases linked yet.
                    </span>
                  ) : null}
                  {detail.aliases.map((alias) => (
                    <span
                      key={alias}
                      className="border-border/60 bg-muted/60 text-foreground inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[12px]"
                    >
                      {alias}
                      <button
                        type="button"
                        className="text-muted-foreground hover:text-foreground"
                        title={`Remove ${alias}`}
                        onClick={() =>
                          patchMutation.mutate({
                            id: detail.id,
                            aliases: detail.aliases.filter((a) => a !== alias),
                          })
                        }
                      >
                        <X className="h-3 w-3" />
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
                        placeholder="name@company.com"
                        autoFocus
                        className="h-7 w-52 text-[12px]"
                      />
                      <Button
                        size="sm"
                        type="submit"
                        className="h-7 px-2.5 text-[12px]"
                        disabled={!aliasDraft.trim() || patchMutation.isPending}
                      >
                        Add
                      </Button>
                      <Button
                        size="sm"
                        type="button"
                        variant="ghost"
                        className="h-7 px-2 text-[12px]"
                        onClick={() => {
                          setAddingAlias(false);
                          setAliasDraft("");
                        }}
                      >
                        Cancel
                      </Button>
                    </form>
                  ) : null}
                </div>
              </div>

              {/* Folders */}
              {detail.folders.length > 0 ? (
                <div>
                  <h3 className="text-muted-foreground mb-2 text-[11.5px] font-medium uppercase tracking-wider">
                    Folders
                  </h3>
                  <div className="flex flex-wrap gap-2">
                    {detail.folders.map((f) => (
                      <span
                        key={f.id}
                        className="border-border/60 bg-card/60 text-foreground inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[12px]"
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
                  <h3 className="text-muted-foreground mb-2 text-[11.5px] font-medium uppercase tracking-wider">
                    Acoustically similar voices
                  </h3>
                  <div className="space-y-1.5">
                    {detail.similarPeople.map((sp) => (
                      <div
                        key={sp.id}
                        className="border-border/60 bg-card/50 flex items-center justify-between gap-2 rounded-lg border px-3 py-2 text-[12.5px]"
                      >
                        <div className="flex items-center gap-2">
                          <button
                            type="button"
                            className="text-foreground font-medium hover:underline"
                            onClick={() => selectPerson(sp.id)}
                          >
                            {sp.displayName}
                          </button>
                          <span className="bg-muted text-muted-foreground rounded px-1.5 py-0.5 text-[11px] tabular-nums">
                            {Math.round(sp.similarity * 100)}% match
                          </span>
                          {sp.kind === "likely_duplicate" ? (
                            <span className="text-amber-600 dark:text-amber-400 text-[11.5px]">
                              Likely duplicate
                            </span>
                          ) : null}
                        </div>
                        {sp.kind === "likely_duplicate" ? (
                          <Button
                            size="sm"
                            variant="outline"
                            className="h-7 text-[12px]"
                            onClick={() =>
                              mergeMutation.mutate({
                                sourceId: sp.id,
                                targetId: detail.id,
                              })
                            }
                          >
                            <GitMerge className="mr-1 h-3 w-3" />
                            Merge
                          </Button>
                        ) : null}
                      </div>
                    ))}
                  </div>
                </div>
              ) : null}

              {/* Meetings List */}
              <div>
                <h3 className="text-muted-foreground mb-2 text-[11.5px] font-medium uppercase tracking-wider">
                  Meetings ({detail.meetings.length})
                </h3>
                {detail.meetings.length === 0 ? (
                  <p className="text-muted-foreground text-[12.5px]">
                    No meetings linked to this name yet.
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
                          className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                        >
                          <div className="flex min-w-0 items-center gap-2.5">
                            {m.hasAudio ? (
                              <Button
                                size="icon"
                                variant="ghost"
                                className="h-7 w-7 shrink-0"
                                title="Play speaker clip from this meeting"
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
                                    `/meetings?id=${encodeURIComponent(m.id)}`,
                                  )
                                }
                                className="text-foreground group flex items-center gap-1.5 text-left text-[13.5px] font-medium hover:underline"
                              >
                                <span className="truncate">{m.title}</span>
                                <ExternalLink className="text-muted-foreground h-3 w-3 shrink-0 opacity-0 transition-opacity group-hover:opacity-100" />
                              </button>
                              <div className="text-muted-foreground mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11.5px]">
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

                          <div className="flex shrink-0 items-center gap-2">
                            {m.status === "confirmed" ? (
                              <span className="rounded-full bg-emerald-500/12 px-2 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-300">
                                Confirmed
                              </span>
                            ) : m.status === "auto" ? (
                              <span className="rounded-full bg-sky-500/12 px-2 py-0.5 text-[11px] font-medium text-sky-700 dark:text-sky-300">
                                {m.source === "calendar_1on1"
                                  ? "Calendar 1:1"
                                  : m.confidence !== null
                                    ? `Auto · ${Math.round(m.confidence * 100)}%`
                                    : "Auto"}
                              </span>
                            ) : (
                              <div className="flex items-center gap-1.5">
                                <span className="rounded-full bg-amber-500/12 px-2 py-0.5 text-[11px] font-medium text-amber-700 dark:text-amber-300">
                                  {m.confidence !== null
                                    ? `Suggested · ${Math.round(m.confidence * 100)}%`
                                    : "Suggested"}
                                </span>
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  className="h-6 px-2 text-[11px]"
                                  disabled={confirmSpeakerMutation.isPending}
                                  onClick={() =>
                                    confirmSpeakerMutation.mutate({
                                      meetingId: m.id,
                                      speakerLabel: m.speakerLabel,
                                      displayName: detail.displayName,
                                    })
                                  }
                                >
                                  Confirm
                                </Button>
                              </div>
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
    </div>
  );
}
