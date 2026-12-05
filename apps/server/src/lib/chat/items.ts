import type { DatabaseSync } from "node:sqlite";
import { actionItemKey, parseSummary } from "../meetings/folder-overview.js";
import { ledgerCovers, readLedger } from "./loop/ledger.js";
import { doneActionKeys, loadMeetingMeta, normalizeName } from "./tools.js";

export interface ScopeItem {
  kind: "action" | "decision" | "question";
  text: string;
  status: "open" | "done";
  owner: string | null;
  due: string | null;
  meetingId: string;
  meetingTitle: string | null;
  startedAt: number | null;
  reason?: string | null;
  blockedBy?: string | null;
}

/**
 * Loads action items, decisions, and open questions across `meetingIds`.
 * Uses the rich item ledger when available; otherwise reads `meeting_summaries`.
 */
export function loadScopeItems(
  db: DatabaseSync,
  meetingIds: readonly string[],
  opts: {
    kind?: "action" | "decision" | "question" | null;
    status?: "open" | "done" | "all";
    owner?: string | null;
    dateFromMs?: number | null;
    limit?: number;
  } = {},
): ScopeItem[] {
  if (meetingIds.length === 0) return [];
  const limit = opts.limit ?? 30;
  const status = opts.status ?? "open";
  const kind = opts.kind ?? null;
  const ownerNorm = opts.owner ? normalizeName(opts.owner) : null;

  if (ledgerCovers(db, meetingIds)) {
    const res = readLedger(db, meetingIds, {
      status,
      kind,
      owner: opts.owner ?? null,
      meetingIds: [...meetingIds],
      dateFrom: opts.dateFromMs ?? null,
      limit,
    });
    return res.items.map((it) => {
      const latest = it.marks.at(-1);
      const mi = loadMeetingMeta(db, latest?.meetingId ?? it.firstMeetingId);
      const lastOwner =
        [...it.marks].reverse().find((m) => m.owner)?.owner ?? null;
      return {
        kind: it.kind,
        text: it.text,
        status: it.nowStatus === "done" ? "done" : "open",
        owner: lastOwner,
        due: null,
        meetingId: latest?.meetingId ?? it.firstMeetingId,
        meetingTitle: mi?.title ?? null,
        startedAt: latest?.date ?? it.firstDate,
        reason: latest?.quoteOk ? latest.reason : null,
        blockedBy: latest?.quoteOk ? latest.blockedBy : null,
      };
    });
  }

  const rows = db
    .prepare(
      `SELECT m.id, m.title, m.folder_id, COALESCE(m.started_at, m.created_at) AS at, s.summary_json
         FROM meetings m
         JOIN meeting_summaries s ON s.meeting_id = m.id
        WHERE m.id IN (SELECT value FROM json_each(?))
        ORDER BY COALESCE(m.started_at, m.created_at) DESC`,
    )
    .all(JSON.stringify(meetingIds)) as {
    id: string;
    title: string | null;
    folder_id: string | null;
    at: number | null;
    summary_json: string | null;
  }[];

  const doneByFolder = new Map<string, Set<string>>();
  const isDone = (folderId: string | null, meetingId: string, task: string) => {
    const k = folderId ?? "__unfiled__";
    let set = doneByFolder.get(k);
    if (!set) {
      set = doneActionKeys(db, folderId);
      doneByFolder.set(k, set);
    }
    return set.has(actionItemKey(meetingId, task));
  };

  const out: ScopeItem[] = [];
  for (const r of rows) {
    if (opts.dateFromMs != null && (r.at ?? 0) < opts.dateFromMs) continue;
    const parsed = parseSummary(r.summary_json);
    if (!parsed) continue;
    if (!kind || kind === "action") {
      for (const a of parsed.actionItems) {
        const done = isDone(r.folder_id, r.id, a.task);
        if (status === "open" && done) continue;
        if (status === "done" && !done) continue;
        if (
          ownerNorm &&
          (!a.owner || !normalizeName(a.owner).includes(ownerNorm))
        ) {
          continue;
        }
        out.push({
          kind: "action",
          text: a.task,
          status: done ? "done" : "open",
          owner: a.owner ?? null,
          due: a.due ?? null,
          meetingId: r.id,
          meetingTitle: r.title,
          startedAt: r.at,
        });
        if (out.length >= limit) return out;
      }
    }
    if (!ownerNorm && kind === "decision") {
      for (const d of parsed.decisions) {
        out.push({
          kind: "decision",
          text: d,
          status: "done",
          owner: null,
          due: null,
          meetingId: r.id,
          meetingTitle: r.title,
          startedAt: r.at,
        });
        if (out.length >= limit) return out;
      }
    }
    if (!ownerNorm && (!kind || kind === "question")) {
      for (const q of parsed.openQuestions) {
        out.push({
          kind: "question",
          text: q,
          status: "open",
          owner: null,
          due: null,
          meetingId: r.id,
          meetingTitle: r.title,
          startedAt: r.at,
        });
        if (out.length >= limit) return out;
      }
    }
  }
  return out;
}
