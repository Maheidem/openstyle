import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { OverviewItemKind } from "@openstyle/validations";
import {
  cutText,
  dominantLanguage,
  loadFolderNotes,
} from "./folder-description.js";
import {
  collectSummaryItems,
  curatedItemKey,
  gistOf,
  groupItems,
  parseSummary,
} from "./folder-overview-pure.js";
import { folderScopeIds } from "./folders.js";

/** Items of the input, at most, newest first. */
export const STANDING_MAX_ACTIONS = 20;
export const STANDING_MAX_DECISIONS = 25;
export const STANDING_MAX_QUESTIONS = 20;
export const STANDING_MAX_MEETINGS = 25;
/** Characters of one input line, at most. */
export const STANDING_LINE_MAX_CHARS = 220;

export interface ScopeMeetingRow {
  id: string;
  folder_id: string;
  title: string | null;
  started_at: number | null;
  duration_ms: number | null;
  calendar_attendees: string | null;
  summary_json: string | null;
  markdown: string | null;
  summary_created_at: number | null;
}

export interface StandingInput {
  /** One line per item, with chronological [M#] aliases so curation can cite sources. */
  lines: string[];
  description: string | null;
  language: string | null;
  /** The hash of what the model reads. */
  hash: string;
  /** Alias ("M1", "M2", ...) -> meeting_id. */
  meetingIdByAlias: Map<string, string>;
}

const oneLine = (text: string) => text.replace(/\s+/g, " ").trim();

export function doneKeys(
  db: DatabaseSync,
  scope: readonly string[],
): Set<string> {
  const rows = db
    .prepare(
      "SELECT item_key FROM folder_action_item_state WHERE folder_id IN (SELECT value FROM json_each(?)) AND done = 1",
    )
    .all(JSON.stringify(scope)) as { item_key: string }[];
  return new Set(rows.map((r) => r.item_key));
}

export function dismissedKeys(
  db: DatabaseSync,
  scope: readonly string[],
  kind: OverviewItemKind,
): Set<string> {
  const rows = db
    .prepare(
      "SELECT item_key FROM folder_item_dismissals WHERE folder_id IN (SELECT value FROM json_each(?)) AND kind = ? AND dismissed = 1",
    )
    .all(JSON.stringify(scope), kind) as { item_key: string }[];
  return new Set(rows.map((r) => r.item_key));
}

/** The meetings of the folders in a scope (a parent and its children), oldest first. */
export function loadScopeMeetings(
  db: DatabaseSync,
  scope: readonly string[],
): ScopeMeetingRow[] {
  return db
    .prepare(
      `SELECT m.id, m.folder_id, m.title, m.started_at, m.duration_ms,
              m.calendar_attendees, s.summary_json, s.markdown,
              s.created_at AS summary_created_at
         FROM meetings m LEFT JOIN meeting_summaries s ON s.meeting_id = m.id
        WHERE m.folder_id IN (SELECT value FROM json_each(?))
        ORDER BY COALESCE(m.started_at, m.created_at), m.id`,
    )
    .all(JSON.stringify(scope)) as unknown as ScopeMeetingRow[];
}

function dayIso(ts: number | null): string | null {
  if (!ts) return null;
  try {
    return new Date(ts).toISOString().slice(0, 10);
  } catch {
    return null;
  }
}

/**
 * The input of the folder standing & curation job: chronological meeting
 * contexts followed by open action items, decisions, and open questions, all
 * tagged with `[M#]` meeting aliases so the model can consolidate duplicates,
 * mark questions answered in later meetings, and cite real sources.
 * Done tasks and dismissed items stay out. Returns null when nothing remains.
 */
export function buildStandingInput(
  db: DatabaseSync,
  folderId: string,
): StandingInput | null {
  const folder = db
    .prepare("SELECT description FROM meeting_folders WHERE id = ?")
    .get(folderId) as { description: string | null } | undefined;
  if (!folder) return null;

  const scope = folderScopeIds(db, folderId);
  const meetings = loadScopeMeetings(db, scope);
  const { decisions, actions, questions } = collectSummaryItems(meetings);
  const done = doneKeys(db, scope);
  const dismissedDecisions = dismissedKeys(db, scope, "decision");
  const dismissedQuestions = dismissedKeys(db, scope, "question");

  const openActions = groupItems(actions, true).filter(
    (g) => !g.keys.some((k) => done.has(k)),
  );
  const activeDecisions = groupItems(decisions, false).filter(
    (g) =>
      !g.keys.some((k) => dismissedDecisions.has(k)) &&
      !dismissedDecisions.has(curatedItemKey("decision", g.text)),
  );
  const activeQuestions = groupItems(questions, false).filter(
    (g) =>
      !g.keys.some((k) => dismissedQuestions.has(k)) &&
      !dismissedQuestions.has(curatedItemKey("question", g.text)),
  );

  if (
    openActions.length === 0 &&
    activeDecisions.length === 0 &&
    activeQuestions.length === 0
  ) {
    return null;
  }

  // Assign deterministic chronological aliases M1..Mn to summarized meetings.
  const aliasByMeetingId = new Map<string, string>();
  const meetingIdByAlias = new Map<string, string>();
  const contextMeetings: { alias: string; day: string | null; gist: string }[] =
    [];
  let idx = 0;
  for (const m of meetings) {
    if (!m.summary_json && !m.markdown) continue;
    idx += 1;
    const alias = `M${idx}`;
    aliasByMeetingId.set(m.id, alias);
    meetingIdByAlias.set(alias, m.id);
    const gist = gistOf(parseSummary(m.summary_json), m.markdown);
    if (gist) {
      contextMeetings.push({ alias, day: dayIso(m.started_at), gist });
    }
  }

  const tagFor = (meetingId: string | undefined): string => {
    const alias = meetingId ? aliasByMeetingId.get(meetingId) : undefined;
    return alias ? `[${alias}] ` : "";
  };
  const line = (
    meetingId: string | undefined,
    label: string,
    text: string,
    extra = "",
  ) =>
    `- ${tagFor(meetingId)}${label}: ${cutText(oneLine(text), STANDING_LINE_MAX_CHARS)}${extra}`;

  const recentContexts = contextMeetings.slice(-STANDING_MAX_MEETINGS);
  const lines = [
    ...recentContexts.map((c) => {
      const head = c.day ? `[${c.alias} · ${c.day}]` : `[${c.alias}]`;
      return `- ${head} Context: ${cutText(oneLine(c.gist), 160)}`;
    }),
    ...openActions.slice(0, STANDING_MAX_ACTIONS).map((a) =>
      line(
        a.sources[0]?.meeting_id,
        "Open task",
        a.text,
        [a.owner && `owner ${a.owner}`, a.due && `due ${a.due}`]
          .filter(Boolean)
          .map((x) => ` (${x})`)
          .join(""),
      ),
    ),
    ...activeDecisions
      .slice(0, STANDING_MAX_DECISIONS)
      .map((d) => line(d.sources[0]?.meeting_id, "Decision", d.text)),
    ...activeQuestions
      .slice(0, STANDING_MAX_QUESTIONS)
      .map((q) => line(q.sources[0]?.meeting_id, "Open question", q.text)),
  ];

  const description = folder.description?.trim() || null;
  const language = dominantLanguage(loadFolderNotes(db, folderId));
  const hash = createHash("sha256")
    .update(JSON.stringify([description, language, lines]))
    .digest("hex");
  return { lines, description, language, hash, meetingIdByAlias };
}
