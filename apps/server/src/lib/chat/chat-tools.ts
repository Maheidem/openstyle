import type { DatabaseSync } from "node:sqlite";
import type {
  ChatActionProposalBlock,
  ChatCite,
  ChatTraceStep,
} from "@openstyle/validations";
import { type ToolSet, tool } from "ai";
import { z } from "zod";
import { folderScopeIds } from "../meetings/folders.js";
import { ftsSearch } from "../search/fts.js";
import {
  hitText as defaultHitText,
  retrieve as defaultRetrieve,
  type RetrievalScope,
} from "../search/retrieve.js";
import { type ActionRegistry, resolveRawActionProposal } from "./actions.js";
import { normalizeForMatch } from "./citations.js";
import { isoToRange } from "./dates.js";
import { loadScopeItems } from "./items.js";
import {
  formatClock,
  formatIsoDay,
  loadMeetingMeta,
  loadMeetingSummaryText,
  loadTranscriptBlocks,
  meetingSpeakersList,
  scopeMeetingIds,
  speakerResolver,
} from "./tools.js";
import type { SourceMap, TurnScope } from "./types.js";

const READ_WINDOW_MS = 15 * 60_000;
const MAX_RESULT_CHARS = 18_000;

export interface AskToolsDeps {
  retrieve?: typeof defaultRetrieve;
  hitText?: typeof defaultHitText;
}

export function createAskTools(args: {
  db: DatabaseSync;
  scope: TurnScope;
  sources: SourceMap;
  signal: AbortSignal;
  steps: ChatTraceStep[];
  onStatus?: (stage: "tool", detail: string) => void;
  onSources?: (cites: ChatCite[]) => void;
  actionRegistry?: ActionRegistry | null;
  collectedProposals?: ChatActionProposalBlock[];
  deps?: AskToolsDeps;
}): ToolSet {
  const {
    db,
    scope,
    sources,
    signal,
    steps,
    onStatus,
    onSources,
    actionRegistry,
    collectedProposals,
  } = args;
  const doRetrieve = args.deps?.retrieve ?? defaultRetrieve;
  const doHitText = args.deps?.hitText ?? defaultHitText;

  const allowedIds = () => new Set(scopeMeetingIds(db, scope));

  const retrievalScope = (meetingIds?: string[]): RetrievalScope => {
    if (meetingIds && meetingIds.length === 1 && meetingIds[0]) {
      return { kind: "meeting", meetingId: meetingIds[0] };
    }
    if (scope.kind === "meeting" && scope.id) {
      return { kind: "meeting", meetingId: scope.id };
    }
    if (scope.kind === "folder" && scope.id) {
      return { kind: "folder", folderId: scope.id };
    }
    return { kind: "all" };
  };

  return {
    search: tool({
      description:
        "Search meeting transcripts and summaries by meaning and keywords. Use a self-contained phrase with names or topics.",
      inputSchema: z.object({
        query: z.string().min(2).describe("Self-contained search query"),
        meeting_ids: z
          .array(z.string())
          .max(10)
          .optional()
          .describe("Optional list of meeting IDs to restrict search"),
        date_from: z.string().optional().describe("YYYY-MM-DD"),
        date_to: z.string().optional().describe("YYYY-MM-DD"),
        kind: z.enum(["transcript", "summary"]).optional(),
        k: z.number().int().min(1).max(20).optional(),
      }),
      execute: async (input) => {
        const t0 = Date.now();
        onStatus?.("tool", `search:${input.query.slice(0, 60)}`);
        const allowed = allowedIds();
        const filteredIds = input.meeting_ids?.filter((id) => allowed.has(id));
        if (input.meeting_ids && filteredIds?.length === 0) {
          return "None of the requested meeting IDs are in this scope.";
        }
        const range =
          input.date_from || input.date_to
            ? isoToRange(input.date_from ?? null, input.date_to ?? null)
            : null;
        if ((input.date_from || input.date_to) && !range) {
          return "Invalid date range. Use YYYY-MM-DD with date_from <= date_to.";
        }

        const k = input.k ?? 10;
        const rScope = retrievalScope(filteredIds);
        const rows: {
          meetingId: string;
          kind: "transcript" | "summary";
          startMs: number | null;
          endMs: number | null;
          text: string;
        }[] = [];

        try {
          const res = await doRetrieve({
            query: { kind: "text", text: input.query },
            scope: rScope,
            ...(range ? { dateRange: range } : {}),
            k,
            mode: "hybrid",
            rerank: { candidates: 24 },
            signal,
          });
          if (res.status === "ok") {
            for (const h of res.hits) {
              if (h.kind !== "transcript" && h.kind !== "summary") continue;
              if (input.kind && h.kind !== input.kind) continue;
              if (filteredIds && !filteredIds.includes(h.meetingId)) continue;
              const text = doHitText(h, 1200);
              if (text.trim()) {
                rows.push({
                  meetingId: h.meetingId,
                  kind: h.kind,
                  startMs: h.startMs,
                  endMs: h.endMs,
                  text,
                });
              }
            }
          }
        } catch (err) {
          if (signal.aborted) throw err;
        }

        if (rows.length === 0) {
          const folderKeys =
            rScope.kind === "folder"
              ? folderScopeIds(db, rScope.folderId)
              : undefined;
          const fts = ftsSearch(db, {
            text: input.query,
            ...(filteredIds ? { allowMeetingIds: filteredIds } : {}),
            ...(rScope.kind === "meeting"
              ? { allowMeetingIds: [rScope.meetingId] }
              : {}),
            ...(folderKeys ? { folderKeys } : {}),
            k,
          });
          for (const h of fts) {
            if (h.kind !== "transcript" && h.kind !== "summary") continue;
            if (input.kind && h.kind !== input.kind) continue;
            const text = doHitText(
              {
                chunkId: h.chunkId,
                meetingId: h.meetingId,
                score: 0,
                ordinal: h.ordinal,
                kind: h.kind,
                startMs: h.startMs,
                endMs: h.endMs,
              },
              1200,
            );
            if (text.trim()) {
              rows.push({
                meetingId: h.meetingId,
                kind: h.kind,
                startMs: h.startMs,
                endMs: h.endMs,
                text,
              });
            }
          }
        }

        const out: string[] = [];
        let chars = 0;
        for (const r of rows) {
          const meta = loadMeetingMeta(db, r.meetingId);
          if (!meta) continue;
          const nameOf = speakerResolver(db, r.meetingId);
          const speakers =
            r.kind === "transcript" && r.startMs !== null
              ? (
                  db
                    .prepare(
                      `SELECT DISTINCT speaker_label, source FROM meeting_segments
                        WHERE meeting_id = ? AND status = 'ok' AND start_ms >= ? AND start_ms <= ?`,
                    )
                    .all(r.meetingId, r.startMs, r.endMs ?? r.startMs) as {
                    speaker_label: string | null;
                    source: string;
                  }[]
                ).map((s) =>
                  s.speaker_label
                    ? nameOf(s.speaker_label)
                    : s.source === "mic"
                      ? "Me"
                      : "Them",
                )
              : [];
          const src = sources.add({
            kind: r.kind,
            meetingId: r.meetingId,
            title: meta.title,
            startedAt: meta.at,
            startMs: r.startMs,
            endMs: r.endMs,
            itemId: null,
            text: r.text,
          });
          const header = `[${src.label}] "${meta.title ?? "Untitled"}" (${formatIsoDay(meta.at)}${r.startMs !== null ? ` @${formatClock(r.startMs)}` : ""}${speakers.length ? `, speakers: ${[...new Set(speakers)].join(", ")}` : ""})`;
          const entry = `${header}\n${r.text}`;
          if (out.length > 0 && chars + entry.length > MAX_RESULT_CHARS) break;
          chars += entry.length;
          out.push(entry);
        }

        steps.push({
          stage: "tool",
          name: "search",
          rows: out.length,
          ms: Date.now() - t0,
          note: input.query.slice(0, 80),
        });
        onSources?.(sources.allCites());
        return out.length > 0
          ? out.join("\n\n")
          : "No passages matched this query. Try broader terms or list_meetings.";
      },
    }),

    read_meeting: tool({
      description:
        "Read the full summary or a transcript slice (up to 15 minutes) of one meeting.",
      inputSchema: z.object({
        meeting_id: z.string().min(1),
        part: z.enum(["summary", "transcript"]).default("summary"),
        from_minute: z
          .number()
          .min(0)
          .optional()
          .describe("Start minute for transcript reading (default 0)"),
      }),
      execute: async (input) => {
        const t0 = Date.now();
        onStatus?.("tool", `read_meeting:${input.part}`);
        const allowed = allowedIds();
        if (!allowed.has(input.meeting_id)) {
          return "That meeting is outside the current scope.";
        }
        const meta = loadMeetingMeta(db, input.meeting_id);
        if (!meta) return "Meeting not found.";

        if (input.part === "summary") {
          const sum = loadMeetingSummaryText(db, input.meeting_id);
          if (!sum) return "This meeting has no summary. Try part=transcript.";
          const src = sources.add({
            kind: "summary",
            meetingId: input.meeting_id,
            title: meta.title,
            startedAt: meta.at,
            startMs: null,
            endMs: null,
            itemId: null,
            text: sum.text,
            citeText: sum.overview || sum.text.slice(0, 320),
          });
          steps.push({
            stage: "tool",
            name: "read_meeting",
            rows: 1,
            ms: Date.now() - t0,
            note: "summary",
          });
          onSources?.(sources.allCites());
          return `[${src.label}] "${meta.title ?? "Untitled"}" (${formatIsoDay(meta.at)}):\n${sum.text}`;
        }

        const fromMs = Math.round((input.from_minute ?? 0) * 60_000);
        const toMs = fromMs + READ_WINDOW_MS;
        const blocks = loadTranscriptBlocks(db, input.meeting_id, {
          fromMs,
          toMs,
        });
        if (blocks.length === 0) {
          return `No transcript segments found from minute ${input.from_minute ?? 0}.`;
        }
        const lines: string[] = [];
        let chars = 0;
        for (const b of blocks) {
          const src = sources.add({
            kind: "transcript",
            meetingId: input.meeting_id,
            title: meta.title,
            startedAt: meta.at,
            startMs: b.startMs,
            endMs: b.endMs,
            itemId: null,
            text: b.text,
          });
          sources.segments.set(src.label, b.segments);
          const entry = `[${src.label}] (${formatClock(b.startMs)})\n${b.text}`;
          if (lines.length > 0 && chars + entry.length > MAX_RESULT_CHARS)
            break;
          chars += entry.length;
          lines.push(entry);
        }
        const endRow = db
          .prepare(
            "SELECT MAX(COALESCE(end_ms, start_ms)) AS e FROM meeting_segments WHERE meeting_id = ? AND status = 'ok'",
          )
          .get(input.meeting_id) as { e: number | null };
        const hasMore = (endRow?.e ?? 0) > toMs;
        steps.push({
          stage: "tool",
          name: "read_meeting",
          rows: lines.length,
          ms: Date.now() - t0,
          note: `transcript@${input.from_minute ?? 0}m`,
        });
        onSources?.(sources.allCites());
        return `${lines.join("\n\n")}${hasMore ? `\n\n(More transcript available: call read_meeting with from_minute=${Math.ceil(toMs / 60_000)})` : ""}`;
      },
    }),

    list_meetings: tool({
      description:
        "List meetings in scope with IDs, dates, titles, participants, and brief overviews.",
      inputSchema: z.object({
        date_from: z.string().optional().describe("YYYY-MM-DD"),
        date_to: z.string().optional().describe("YYYY-MM-DD"),
        participant: z.string().optional(),
        limit: z.number().int().min(1).max(60).optional(),
      }),
      execute: async (input) => {
        const t0 = Date.now();
        onStatus?.("tool", "list_meetings");
        const range =
          input.date_from || input.date_to
            ? isoToRange(input.date_from ?? null, input.date_to ?? null)
            : null;
        if ((input.date_from || input.date_to) && !range) {
          return "Invalid date range. Use YYYY-MM-DD.";
        }
        const whoNorm = input.participant
          ? normalizeForMatch(input.participant)
          : null;
        const ids = scopeMeetingIds(db, scope).reverse();
        const limit = input.limit ?? 30;
        const lines: string[] = [];
        for (const id of ids) {
          const meta = loadMeetingMeta(db, id);
          if (!meta) continue;
          if (
            range &&
            ((meta.at ?? 0) < range.fromMs || (meta.at ?? 0) >= range.toMs)
          ) {
            continue;
          }
          const speakers = meetingSpeakersList(db, id);
          if (
            whoNorm &&
            !speakers.some((s) => normalizeForMatch(s).includes(whoNorm))
          ) {
            continue;
          }
          const sum = loadMeetingSummaryText(db, id);
          const overview = sum?.overview
            ? ` — ${sum.overview.replace(/\s+/g, " ").slice(0, 140)}`
            : "";
          lines.push(
            `- id=${id} | ${formatIsoDay(meta.at)} | "${meta.title ?? "Untitled"}"${speakers.length ? ` | speakers: ${speakers.join(", ")}` : ""}${overview}`,
          );
          if (lines.length >= limit) break;
        }
        steps.push({
          stage: "tool",
          name: "list_meetings",
          rows: lines.length,
          ms: Date.now() - t0,
          note: null,
        });
        return lines.length > 0
          ? `${lines.length} meeting(s):\n${lines.join("\n")}`
          : "No meetings matched those filters.";
      },
    }),

    list_items: tool({
      description:
        "List action items, decisions, or open questions across meetings in scope.",
      inputSchema: z.object({
        kind: z.enum(["action", "decision", "question"]).optional(),
        status: z.enum(["open", "done", "all"]).optional(),
        owner: z.string().optional(),
        meeting_ids: z.array(z.string()).max(10).optional(),
        limit: z.number().int().min(1).max(50).optional(),
      }),
      execute: async (input) => {
        const t0 = Date.now();
        onStatus?.("tool", "list_items");
        const allowed = allowedIds();
        const ids = input.meeting_ids
          ? input.meeting_ids.filter((id) => allowed.has(id))
          : [...allowed];
        const items = loadScopeItems(db, ids, {
          kind: input.kind ?? null,
          status: input.status ?? "open",
          owner: input.owner ?? null,
          limit: input.limit ?? 25,
        });
        const lines: string[] = [];
        for (const it of items) {
          const src = sources.add({
            kind: "item",
            meetingId: it.meetingId,
            title: it.meetingTitle,
            startedAt: it.startedAt,
            startMs: null,
            endMs: null,
            itemId: null,
            text: `${it.kind}: ${it.text}${it.owner ? ` (${it.owner})` : ""}`,
          });
          const extra = [
            it.status,
            it.owner ? `owner: ${it.owner}` : "",
            it.due ? `due: ${it.due}` : "",
            it.reason ? `reason: ${it.reason}` : "",
            it.blockedBy ? `blocked by: ${it.blockedBy}` : "",
          ]
            .filter(Boolean)
            .join("; ");
          lines.push(
            `[${src.label}] [${it.kind}] ${it.text} (${extra}) — "${it.meetingTitle ?? "Untitled"}" ${formatIsoDay(it.startedAt)}`,
          );
        }
        steps.push({
          stage: "tool",
          name: "list_items",
          rows: lines.length,
          ms: Date.now() - t0,
          note: null,
        });
        onSources?.(sources.allCites());
        return lines.length > 0
          ? lines.join("\n")
          : "No items matched those filters.";
      },
    }),

    ...(actionRegistry && collectedProposals
      ? {
          propose_action: tool({
            description:
              "Propose a reversible write action for the user to confirm (or auto-apply when the project is auto-allowed). Use short aliases (A#, M#, F#, SP#) from AVAILABLE WRITE TARGETS.",
            inputSchema: z.object({
              type: z.enum([
                "set_action_item_done",
                "set_meeting_tags",
                "move_meeting",
                "rename_meeting",
                "rename_speaker",
              ]),
              item: z.string().optional(),
              done: z.boolean().optional(),
              meeting: z.string().optional(),
              meetings: z.array(z.string()).optional(),
              add: z.array(z.string()).optional(),
              remove: z.array(z.string()).optional(),
              folder: z.string().nullable().optional(),
              create_folder: z.string().optional(),
              title: z.string().optional(),
              speaker: z.string().optional(),
              name: z.string().optional(),
              merge_into: z.string().optional(),
            }),
            execute: async (input) => {
              const t0 = Date.now();
              onStatus?.("tool", `propose_action:${input.type}`);
              const res = resolveRawActionProposal(
                input,
                actionRegistry,
                db,
                scope,
              );
              steps.push({
                stage: "tool",
                name: "propose_action",
                rows: res.ok ? 1 : 0,
                ms: Date.now() - t0,
                note: res.ok ? input.type : res.error,
              });
              if (!res.ok) return `Error: ${res.error}`;
              collectedProposals.push(res.proposal);
              return `Proposed: ${res.proposal.summary}`;
            },
          }),
        }
      : {}),
  };
}
