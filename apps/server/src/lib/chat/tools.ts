import type { DatabaseSync } from "node:sqlite";
import { actionItemKey, parseSummary } from "../meetings/folder-overview.js";
import { folderScopeIds } from "../meetings/folders.js";
import type { TurnScope } from "./types.js";

/** Lower case, no accents, single spaces. */
export function normalizeName(name: string): string {
  return name
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/\s+/g, " ")
    .trim();
}

export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
    : `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function formatIsoDay(ms: number | null): string {
  return ms === null ? "" : new Date(ms).toISOString().slice(0, 10);
}

function scopeSql(
  db: DatabaseSync,
  scope: TurnScope,
): { where: string; params: string[] } {
  if (scope.kind === "meeting") {
    return { where: "m.id = ?", params: [scope.id ?? ""] };
  }
  if (scope.kind === "folder") {
    return {
      where: "m.folder_id IN (SELECT value FROM json_each(?))",
      params: [JSON.stringify(folderScopeIds(db, scope.id ?? ""))],
    };
  }
  return { where: "1 = 1", params: [] };
}

/** Ids of meetings in the scope, oldest first. */
export function scopeMeetingIds(db: DatabaseSync, scope: TurnScope): string[] {
  const { where, params } = scopeSql(db, scope);
  return (
    db
      .prepare(
        `SELECT m.id FROM meetings m WHERE ${where}
          ORDER BY COALESCE(m.started_at, m.created_at), m.id`,
      )
      .all(...params) as { id: string }[]
  ).map((r) => r.id);
}

/** Format a raw diarizer label (e.g. `"2"` -> `"Them 2"`). */
export function formatRawSpeakerLabel(label: string): string {
  return /^\d+$/.test(label) ? `Them ${label}` : label;
}

/** Display name resolver for speaker labels in a meeting, following `merged_into`. */
export function speakerResolver(db: DatabaseSync, meetingId: string) {
  const rows = db
    .prepare(
      "SELECT speaker_label, display_name, merged_into FROM meeting_speakers WHERE meeting_id = ?",
    )
    .all(meetingId) as {
    speaker_label: string;
    display_name: string | null;
    merged_into: string | null;
  }[];
  const byLabel = new Map(rows.map((r) => [r.speaker_label, r]));
  return (label: string): string => {
    let effective = label;
    let row = byLabel.get(label);
    for (let hop = 0; row && hop < 5; hop++) {
      if (row.merged_into) {
        effective = row.merged_into;
        row = byLabel.get(row.merged_into);
      } else break;
    }
    return row?.display_name?.trim() || formatRawSpeakerLabel(effective);
  };
}

export interface MeetingMeta {
  id: string;
  title: string | null;
  at: number | null;
  durationMs: number | null;
  folderId: string | null;
  calendarTitle: string | null;
  calendarAttendees: string[];
}

function parseCalendarAttendeeNames(rawJson: string | null): string[] {
  if (!rawJson) return [];
  try {
    const parsed: unknown = JSON.parse(rawJson);
    if (!Array.isArray(parsed)) return [];
    const names: string[] = [];
    for (const item of parsed) {
      if (!item || typeof item !== "object") continue;
      const r = item as Record<string, unknown>;
      const name =
        typeof r.name === "string" && r.name.trim()
          ? r.name.trim()
          : typeof r.email === "string" && r.email.trim()
            ? r.email.trim()
            : null;
      if (name && !names.includes(name)) names.push(name);
    }
    return names;
  } catch {
    return [];
  }
}

export function loadMeetingMeta(
  db: DatabaseSync,
  meetingId: string,
): MeetingMeta | null {
  const row = db
    .prepare(
      `SELECT id, title, COALESCE(started_at, created_at) AS at, duration_ms, folder_id,
              calendar_title, calendar_attendees
         FROM meetings WHERE id = ?`,
    )
    .get(meetingId) as
    | {
        id: string;
        title: string | null;
        at: number | null;
        duration_ms: number | null;
        folder_id: string | null;
        calendar_title: string | null;
        calendar_attendees: string | null;
      }
    | undefined;
  if (!row) return null;
  return {
    id: row.id,
    title: row.title,
    at: row.at,
    durationMs: row.duration_ms,
    folderId: row.folder_id,
    calendarTitle: row.calendar_title,
    calendarAttendees: parseCalendarAttendeeNames(row.calendar_attendees),
  };
}

export function meetingSpeakersList(
  db: DatabaseSync,
  meetingId: string,
): string[] {
  const rows = db
    .prepare(
      `SELECT DISTINCT display_name FROM meeting_speakers
        WHERE meeting_id = ? AND merged_into IS NULL
          AND display_name IS NOT NULL AND TRIM(display_name) <> ''
        ORDER BY display_name`,
    )
    .all(meetingId) as { display_name: string }[];
  return rows.map((r) => r.display_name.trim());
}

/** Distinct speakers for one meeting (segments' system labels resolved with confirmed names, else `meetingSpeakersList`). */
export function listMeetingSpeakerNames(
  db: DatabaseSync,
  meetingId: string,
): string[] {
  const segRows = db
    .prepare(
      `SELECT speaker_label FROM meeting_segments
        WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL
        GROUP BY speaker_label
        ORDER BY MIN(start_ms), speaker_label`,
    )
    .all(meetingId) as { speaker_label: string }[];
  if (segRows.length === 0) return meetingSpeakersList(db, meetingId);
  const nameOf = speakerResolver(db, meetingId);
  const out: string[] = [];
  for (const r of segRows) {
    const resolved = nameOf(r.speaker_label);
    if (!out.includes(resolved)) out.push(resolved);
  }
  return out;
}

/** Distinct people (speakers + action-item owners) across a scope. */
export function listPeopleInScope(
  db: DatabaseSync,
  scope: TurnScope,
): { id: string; name: string; meetings: number }[] {
  const { where, params } = scopeSql(db, scope);
  const people = new Map<string, { name: string; meetings: Set<string> }>();
  const add = (key: string, name: string, meetingId: string) => {
    const e = people.get(key) ?? { name, meetings: new Set<string>() };
    e.meetings.add(meetingId);
    people.set(key, e);
  };
  const speakers = db
    .prepare(
      `SELECT sp.meeting_id, sp.display_name FROM meeting_speakers sp
         JOIN meetings m ON m.id = sp.meeting_id
        WHERE ${where} AND sp.merged_into IS NULL
          AND sp.display_name IS NOT NULL AND TRIM(sp.display_name) <> ''`,
    )
    .all(...params) as { meeting_id: string; display_name: string }[];
  for (const s of speakers) {
    const clean = s.display_name.trim().replace(/\s+/g, " ");
    add(normalizeName(clean), clean, s.meeting_id);
  }
  const meetings = db
    .prepare(
      `SELECT m.id, s.summary_json FROM meetings m
         LEFT JOIN meeting_summaries s ON s.meeting_id = m.id
        WHERE ${where}`,
    )
    .all(...params) as { id: string; summary_json: string | null }[];
  for (const m of meetings) {
    for (const a of parseSummary(m.summary_json)?.actionItems ?? []) {
      if (!a.owner) continue;
      const clean = a.owner.trim().replace(/\s+/g, " ");
      add(normalizeName(clean), clean, m.id);
    }
  }
  return [...people.entries()]
    .map(([id, e]) => ({ id, name: e.name, meetings: e.meetings.size }))
    .sort((a, b) => b.meetings - a.meetings || a.name.localeCompare(b.name));
}

export function doneActionKeys(
  db: DatabaseSync,
  folderId: string | null,
): Set<string> {
  const rows = (
    folderId
      ? db
          .prepare(
            "SELECT item_key FROM folder_action_item_state WHERE done = 1 AND folder_id = ?",
          )
          .all(folderId)
      : db
          .prepare(
            "SELECT item_key FROM folder_action_item_state WHERE done = 1 AND folder_id IS NULL",
          )
          .all()
  ) as { item_key: string }[];
  return new Set(rows.map((r) => r.item_key));
}

/** Structured summary rendered cleanly, falling back to stored markdown. */
export function loadMeetingSummaryText(
  db: DatabaseSync,
  meetingId: string,
): { text: string; overview: string } | null {
  const row = db
    .prepare(
      `SELECT m.folder_id, s.summary_json, s.markdown
         FROM meetings m
         LEFT JOIN meeting_summaries s ON s.meeting_id = m.id
        WHERE m.id = ?`,
    )
    .get(meetingId) as
    | {
        folder_id: string | null;
        summary_json: string | null;
        markdown: string | null;
      }
    | undefined;
  if (!row) return null;
  const parsed = parseSummary(row.summary_json);
  if (parsed) {
    const done = doneActionKeys(db, row.folder_id);
    const parts: string[] = [];
    if (parsed.overview) parts.push(`Overview: ${parsed.overview}`);
    if (parsed.keyPoints.length > 0) {
      parts.push(
        `Key points:\n${parsed.keyPoints.map((p) => `- ${p}`).join("\n")}`,
      );
    }
    if (parsed.decisions.length > 0) {
      parts.push(
        `Decisions:\n${parsed.decisions.map((d) => `- ${d}`).join("\n")}`,
      );
    }
    if (parsed.actionItems.length > 0) {
      parts.push(
        `Action items:\n${parsed.actionItems
          .map((a) => {
            const isDone = done.has(actionItemKey(meetingId, a.task));
            const owner = a.owner ? ` (owner: ${a.owner})` : "";
            const due = a.due ? ` (due: ${a.due})` : "";
            return `- [${isDone ? "done" : "open"}] ${a.task}${owner}${due}`;
          })
          .join("\n")}`,
      );
    }
    if (parsed.openQuestions.length > 0) {
      parts.push(
        `Open questions:\n${parsed.openQuestions.map((q) => `- ${q}`).join("\n")}`,
      );
    }
    const text = parts.join("\n").trim();
    if (text) return { text, overview: parsed.overview };
  }
  const md = row.markdown?.trim() ?? "";
  if (!md) return null;
  const firstLine = md
    .replace(/^#+\s*/gm, "")
    .replace(/\s+/g, " ")
    .trim();
  return { text: md, overview: firstLine.slice(0, 180) };
}

export interface TranscriptBlock {
  startMs: number;
  endMs: number;
  text: string;
  segments: { startMs: number; text: string }[];
}

const BLOCK_TARGET_CHARS = 500;
const BLOCK_MAX_GAP_MS = 45_000;

/**
 * Loads transcript segments for a meeting (or a `[fromMs, toMs)` slice) and
 * groups consecutive utterances into readable ~500-char speaker blocks so the
 * model gets clean conversational context and each block maps to a real timestamp.
 */
export function loadTranscriptBlocks(
  db: DatabaseSync,
  meetingId: string,
  opts: { fromMs?: number; toMs?: number } = {},
): TranscriptBlock[] {
  const whereParts = ["meeting_id = ?", "status = 'ok'"];
  const params: (string | number)[] = [meetingId];
  if (opts.fromMs !== undefined) {
    whereParts.push("COALESCE(end_ms, start_ms) >= ?");
    params.push(opts.fromMs);
  }
  if (opts.toMs !== undefined) {
    whereParts.push("start_ms < ?");
    params.push(opts.toMs);
  }
  const rows = db
    .prepare(
      `SELECT source, start_ms, end_ms, speaker_label,
              COALESCE(NULLIF(enhanced_text, ''), text) AS t
         FROM meeting_segments
        WHERE ${whereParts.join(" AND ")}
        ORDER BY start_ms, idx, id`,
    )
    .all(...params) as {
    source: "mic" | "system";
    start_ms: number;
    end_ms: number | null;
    speaker_label: string | null;
    t: string | null;
  }[];

  const nameOf = speakerResolver(db, meetingId);
  const blocks: TranscriptBlock[] = [];
  let cur: {
    startMs: number;
    endMs: number;
    lines: string[];
    chars: number;
    segments: { startMs: number; text: string }[];
  } | null = null;

  const flush = () => {
    if (!cur || cur.lines.length === 0) return;
    blocks.push({
      startMs: cur.startMs,
      endMs: cur.endMs,
      text: cur.lines.join("\n"),
      segments: cur.segments,
    });
    cur = null;
  };

  for (const r of rows) {
    const clean = r.t?.replace(/\s+/g, " ").trim();
    if (!clean) continue;
    const who = r.speaker_label
      ? nameOf(r.speaker_label)
      : r.source === "mic"
        ? "Me"
        : "Them";
    const line = `${who}: ${clean}`;
    const startMs = r.start_ms ?? 0;
    const endMs = r.end_ms ?? startMs;

    if (
      cur &&
      (cur.chars + line.length > BLOCK_TARGET_CHARS ||
        startMs - cur.endMs > BLOCK_MAX_GAP_MS)
    ) {
      flush();
    }
    if (!cur) {
      cur = {
        startMs,
        endMs,
        lines: [],
        chars: 0,
        segments: [],
      };
    }
    cur.endMs = Math.max(cur.endMs, endMs);
    cur.lines.push(line);
    cur.chars += line.length + 1;
    cur.segments.push({ startMs, text: line });
  }
  flush();
  return blocks;
}
