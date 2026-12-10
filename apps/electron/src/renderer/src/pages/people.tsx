import { PageHeader, PageShell } from "@renderer/components/page-chrome";
import { Button } from "@renderer/components/ui/button";
import { Input } from "@renderer/components/ui/input";
import { getClient } from "@renderer/lib/api";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Check,
  GitMerge,
  Mic,
  Pencil,
  Search,
  Trash2,
  Users,
  X,
} from "lucide-react";
import { useMemo, useState } from "react";

interface VoiceprintItem {
  id: string;
  displayName: string;
  sampleCount: number;
  totalSpeechMs: number;
  meetingCount: number;
  updatedAt: number;
  createdAt: number;
}

const VOICEPRINTS_QUERY_KEY = ["voiceprints"] as const;

function formatSpeechDuration(ms: number): string {
  const totalSec = Math.max(0, Math.round(ms / 1000));
  if (totalSec < 60) return `${totalSec}s`;
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return secs > 0 ? `${mins}m ${secs}s` : `${mins}m`;
}

function formatDate(ts: number): string {
  try {
    return new Intl.DateTimeFormat(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
    }).format(new Date(ts));
  } catch {
    return "";
  }
}

function initialsFor(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return "?";
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return `${parts[0][0] ?? ""}${parts[parts.length - 1][0] ?? ""}`.toUpperCase();
}

export default function PeoplePage(): React.JSX.Element {
  const queryClient = useQueryClient();
  const [search, setSearch] = useState("");
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [mergingId, setMergingId] = useState<string | null>(null);
  const [mergeTargetId, setMergeTargetId] = useState<string>("");
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [confirmClearAll, setConfirmClearAll] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);

  const { data: voiceprints = [], isLoading } = useQuery({
    queryKey: VOICEPRINTS_QUERY_KEY,
    queryFn: async (): Promise<VoiceprintItem[]> => {
      const res = await getClient().api.voiceprints.$get();
      if (!res.ok) throw new Error("Failed to load voiceprints");
      const body = await res.json();
      return body.voiceprints;
    },
  });

  const invalidate = () =>
    queryClient.invalidateQueries({ queryKey: VOICEPRINTS_QUERY_KEY });

  const renameMutation = useMutation({
    mutationFn: async ({
      id,
      displayName,
    }: {
      id: string;
      displayName: string;
    }) => {
      const res = await getClient().api.voiceprints[":id"].$patch({
        param: { id },
        json: { displayName },
      });
      if (!res.ok) {
        const body = (await res.json().catch(() => ({}))) as {
          error?: string;
        };
        throw new Error(
          res.status === 409
            ? "A person with that name already exists — use Merge instead."
            : (body.error ?? "Failed to rename voiceprint"),
        );
      }
    },
    onSuccess: () => {
      setRenamingId(null);
      setActionError(null);
      void invalidate();
    },
    onError: (err: Error) => {
      setActionError(err.message);
    },
  });

  const mergeMutation = useMutation({
    mutationFn: async ({
      sourceId,
      targetId,
    }: {
      sourceId: string;
      targetId: string;
    }) => {
      const res = await getClient().api.voiceprints.merge.$post({
        json: { sourceId, targetId },
      });
      if (!res.ok) {
        const body = (await res.json().catch(() => ({}))) as {
          error?: string;
        };
        throw new Error(body.error ?? "Failed to merge voiceprints");
      }
    },
    onSuccess: () => {
      setMergingId(null);
      setMergeTargetId("");
      setActionError(null);
      void invalidate();
    },
    onError: (err: Error) => {
      setActionError(err.message);
    },
  });

  const deleteMutation = useMutation({
    mutationFn: async (id: string) => {
      const res = await getClient().api.voiceprints[":id"].$delete({
        param: { id },
      });
      if (!res.ok) throw new Error("Failed to delete voiceprint");
    },
    onSuccess: () => {
      setDeletingId(null);
      setActionError(null);
      void invalidate();
    },
    onError: (err: Error) => {
      setActionError(err.message);
    },
  });

  const clearAllMutation = useMutation({
    mutationFn: async () => {
      const res = await getClient().api.voiceprints.$delete();
      if (!res.ok) throw new Error("Failed to clear voiceprints");
    },
    onSuccess: () => {
      setConfirmClearAll(false);
      setActionError(null);
      void invalidate();
    },
    onError: (err: Error) => {
      setActionError(err.message);
    },
  });

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return voiceprints;
    return voiceprints.filter((vp) => vp.displayName.toLowerCase().includes(q));
  }, [voiceprints, search]);

  const startRename = (vp: VoiceprintItem) => {
    setActionError(null);
    setMergingId(null);
    setDeletingId(null);
    setRenamingId(vp.id);
    setRenameDraft(vp.displayName);
  };

  const startMerge = (vp: VoiceprintItem) => {
    setActionError(null);
    setRenamingId(null);
    setDeletingId(null);
    setMergingId(vp.id);
    const firstTarget = voiceprints.find((other) => other.id !== vp.id);
    setMergeTargetId(firstTarget?.id ?? "");
  };

  return (
    <PageShell>
      <div className="mx-auto max-w-[760px] pb-12">
        <PageHeader
          title="People"
          subtitle="Voiceprints learned locally when you confirm or rename speakers in meetings. Everything stays private on your Mac."
        />

        {actionError && (
          <div
            role="alert"
            className="bg-destructive/10 text-destructive mb-4 flex items-center justify-between rounded-[10px] px-3.5 py-2.5 text-[13px]"
          >
            <span>{actionError}</span>
            <button
              type="button"
              onClick={() => setActionError(null)}
              className="text-destructive/70 hover:text-destructive ml-3"
              aria-label="Dismiss error"
            >
              <X className="size-4" />
            </button>
          </div>
        )}

        {isLoading ? (
          <div className="text-muted-foreground py-12 text-center text-[13px]">
            Loading voiceprints…
          </div>
        ) : voiceprints.length === 0 ? (
          <div
            data-testid="people-empty"
            className="border-border bg-card flex flex-col items-center rounded-[14px] border px-6 py-12 text-center"
          >
            <div className="bg-muted text-muted-foreground mb-3.5 flex size-11 items-center justify-center rounded-full">
              <Users className="size-5" />
            </div>
            <h2 className="text-foreground m-0 text-[15px] font-medium">
              No voiceprints yet
            </h2>
            <p className="text-muted-foreground mt-1.5 max-w-[400px] text-[13px] leading-relaxed">
              Confirm or rename a speaker in any meeting transcript and
              Openstyle will learn their voice locally to recognize them
              automatically in future meetings.
            </p>
          </div>
        ) : (
          <>
            <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
              <div className="relative min-w-[220px] flex-1">
                <Search className="text-muted-foreground pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2" />
                <Input
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  placeholder="Search people…"
                  className="h-9 pl-8 text-[13px]"
                  data-testid="people-search"
                />
              </div>
              <div className="flex items-center gap-2">
                <span className="text-muted-foreground text-[12px]">
                  {voiceprints.length}{" "}
                  {voiceprints.length === 1 ? "voiceprint" : "voiceprints"}
                </span>
                {confirmClearAll ? (
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="sm"
                      variant="destructive"
                      disabled={clearAllMutation.isPending}
                      onClick={() => clearAllMutation.mutate()}
                      data-testid="people-clear-all-confirm"
                    >
                      Forget all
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
                    variant="outline"
                    onClick={() => setConfirmClearAll(true)}
                    data-testid="people-clear-all"
                  >
                    Clear all
                  </Button>
                )}
              </div>
            </div>

            {filtered.length === 0 ? (
              <div className="text-muted-foreground py-10 text-center text-[13px]">
                No people match "{search}".
              </div>
            ) : (
              <div
                className="border-border bg-card divide-border divide-y rounded-[14px] border"
                data-testid="people-list"
              >
                {filtered.map((vp) => {
                  const isRenaming = renamingId === vp.id;
                  const isMerging = mergingId === vp.id;
                  const isDeleting = deletingId === vp.id;
                  const mergeTargets = voiceprints.filter(
                    (other) => other.id !== vp.id,
                  );

                  return (
                    <div
                      key={vp.id}
                      className="flex flex-col gap-2.5 px-4 py-3.5"
                      data-testid={`voiceprint-row-${vp.id}`}
                    >
                      <div className="flex items-center justify-between gap-3">
                        <div className="flex min-w-0 flex-1 items-center gap-3">
                          <div className="bg-muted text-foreground/80 flex size-9 shrink-0 items-center justify-center rounded-full text-[12px] font-medium">
                            {initialsFor(vp.displayName)}
                          </div>
                          <div className="min-w-0 flex-1">
                            {isRenaming ? (
                              <form
                                className="flex items-center gap-1.5"
                                onSubmit={(e) => {
                                  e.preventDefault();
                                  const trimmed = renameDraft.trim();
                                  if (!trimmed) return;
                                  renameMutation.mutate({
                                    id: vp.id,
                                    displayName: trimmed,
                                  });
                                }}
                              >
                                <Input
                                  value={renameDraft}
                                  onChange={(e) =>
                                    setRenameDraft(e.target.value)
                                  }
                                  className="h-8 max-w-[260px] text-[13px]"
                                  autoFocus
                                  onKeyDown={(e) => {
                                    if (e.key === "Escape") setRenamingId(null);
                                  }}
                                />
                                <Button
                                  type="submit"
                                  size="sm"
                                  variant="secondary"
                                  disabled={
                                    renameMutation.isPending ||
                                    !renameDraft.trim()
                                  }
                                >
                                  <Check className="size-3.5" />
                                </Button>
                                <Button
                                  type="button"
                                  size="sm"
                                  variant="ghost"
                                  onClick={() => setRenamingId(null)}
                                >
                                  <X className="size-3.5" />
                                </Button>
                              </form>
                            ) : (
                              <div className="text-foreground truncate text-[14px] font-medium">
                                {vp.displayName}
                              </div>
                            )}
                            <div className="text-muted-foreground mt-0.5 flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[12px]">
                              <span className="inline-flex items-center gap-1">
                                <Mic className="size-3" />
                                {vp.sampleCount}{" "}
                                {vp.sampleCount === 1 ? "sample" : "samples"}
                                {vp.totalSpeechMs > 0
                                  ? ` (${formatSpeechDuration(vp.totalSpeechMs)})`
                                  : ""}
                              </span>
                              <span>·</span>
                              <span>
                                {vp.meetingCount}{" "}
                                {vp.meetingCount === 1 ? "meeting" : "meetings"}
                              </span>
                              <span>·</span>
                              <span>Updated {formatDate(vp.updatedAt)}</span>
                            </div>
                          </div>
                        </div>

                        {!isRenaming && (
                          <div className="flex shrink-0 items-center gap-1">
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => startRename(vp)}
                              title="Rename"
                              aria-label={`Rename ${vp.displayName}`}
                            >
                              <Pencil className="size-3.5" />
                            </Button>
                            {mergeTargets.length > 0 && (
                              <Button
                                size="sm"
                                variant="ghost"
                                onClick={() => startMerge(vp)}
                                title="Merge into another person"
                                aria-label={`Merge ${vp.displayName}`}
                              >
                                <GitMerge className="size-3.5" />
                              </Button>
                            )}
                            <Button
                              size="sm"
                              variant="ghost"
                              className="text-muted-foreground hover:text-destructive"
                              onClick={() => {
                                setRenamingId(null);
                                setMergingId(null);
                                setDeletingId(vp.id);
                              }}
                              title="Forget voiceprint"
                              aria-label={`Delete ${vp.displayName}`}
                            >
                              <Trash2 className="size-3.5" />
                            </Button>
                          </div>
                        )}
                      </div>

                      {isMerging && mergeTargets.length > 0 && (
                        <div className="bg-muted/50 flex flex-wrap items-center gap-2 rounded-[8px] px-3 py-2 text-[12.5px]">
                          <span className="text-muted-foreground">
                            Merge <strong>{vp.displayName}</strong> into:
                          </span>
                          <select
                            value={mergeTargetId}
                            onChange={(e) => setMergeTargetId(e.target.value)}
                            className="border-border bg-background text-foreground h-7 rounded-[6px] border px-2 text-[12.5px]"
                          >
                            {mergeTargets.map((t) => (
                              <option key={t.id} value={t.id}>
                                {t.displayName}
                              </option>
                            ))}
                          </select>
                          <Button
                            size="sm"
                            disabled={mergeMutation.isPending || !mergeTargetId}
                            onClick={() =>
                              mergeMutation.mutate({
                                sourceId: vp.id,
                                targetId: mergeTargetId,
                              })
                            }
                          >
                            Merge
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => setMergingId(null)}
                          >
                            Cancel
                          </Button>
                        </div>
                      )}

                      {isDeleting && (
                        <div className="bg-destructive/10 flex flex-wrap items-center justify-between gap-2 rounded-[8px] px-3 py-2 text-[12.5px]">
                          <span className="text-destructive">
                            Forget voiceprint for{" "}
                            <strong>{vp.displayName}</strong>? Existing meeting
                            transcripts are not changed.
                          </span>
                          <div className="flex items-center gap-1.5">
                            <Button
                              size="sm"
                              variant="destructive"
                              disabled={deleteMutation.isPending}
                              onClick={() => deleteMutation.mutate(vp.id)}
                            >
                              Forget
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setDeletingId(null)}
                            >
                              Cancel
                            </Button>
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </>
        )}
      </div>
    </PageShell>
  );
}
