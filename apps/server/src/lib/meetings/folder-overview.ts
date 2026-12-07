import type { DatabaseSync } from "node:sqlite";
import type {
  FolderOverview,
  OverviewActionItem,
  OverviewItemKind,
  OverviewSource,
} from "@openstyle/validations";
import {
  buildStandingInput,
  dismissedKeys,
  doneKeys,
  loadScopeMeetings,
  type ScopeMeetingRow,
} from "./folder-curation-input.js";
import { cutText } from "./folder-description.js";
import {
  actionItemKey,
  collectSummaryItems,
  curatedItemKey,
  gistOf,
  groupItems,
  type ItemGroup,
  normalizeItemText,
  OVERVIEW_GIST_CHARS,
  type ParsedSummary,
  parseSummary,
  type RawItem,
  type StoredCuratedItem,
  sameOverviewItem,
} from "./folder-overview-pure.js";
import { folderScopeIds, IN_SCOPE_OF_F } from "./folders.js";
import { stageCountColumns, stageCountsOf } from "./stage-needs.js";

// The Overview of a folder (issue #374, specs/folder-project-page.md). Code
// computes it from stored data on every read, combining raw summary extracts
// with saved folder-level curation when present. No LLM call during GET.

/** Timeline entries, at most. `counts.meetings` holds the full number. */
export const OVERVIEW_TIMELINE_LIMIT = 100;
/** People in the answer, at most. */
export const OVERVIEW_PEOPLE_LIMIT = 30;

export {
  actionItemKey,
  curatedItemKey,
  gistOf,
  groupItems,
  type ItemGroup,
  normalizeItemText,
  OVERVIEW_GIST_CHARS,
  type ParsedSummary,
  parseSummary,
  type RawItem,
  type StoredCuratedItem,
  sameOverviewItem,
};

const textOrNull = (v: unknown): string | null =>
  typeof v === "string" && v.trim() !== "" ? v.trim() : null;

const attendeeNames = (json: string | null): string[] => {
  if (!json) return [];
  try {
    const list: unknown = JSON.parse(json);
    if (!Array.isArray(list)) return [];
    return list.flatMap((a) => {
      const r = (a ?? {}) as Record<string, unknown>;
      const name = textOrNull(r.name) ?? textOrNull(r.email);
      return name ? [name] : [];
    });
  } catch {
    return [];
  }
};

// ---------------------------------------------------------------------------
// The Overview
// ---------------------------------------------------------------------------

interface FolderRow {
  id: string;
  name: string;
  description: string | null;
  color: string | null;
  meeting_count: number;
  first_meeting_at: number | null;
  last_meeting_at: number | null;
  total_duration_ms: number;
  need_transcribe: number;
  need_transcribe_no_audio: number;
  need_summarize: number;
  need_enhance: number;
  need_title: number;
}

const startOf = (s: OverviewSource) => s.started_at ?? 0;

function parseCuratedList(
  json: string | null,
  kind: OverviewItemKind,
  meetingById: Map<string, OverviewSource>,
  dismissed: ReadonlySet<string>,
): { key: string; text: string; sources: OverviewSource[] }[] | null {
  if (json === null) return null;
  try {
    const parsed: unknown = JSON.parse(json);
    if (!Array.isArray(parsed)) return null;
    const out: { key: string; text: string; sources: OverviewSource[] }[] = [];
    const seen = new Set<string>();
    for (const entry of parsed) {
      const rec = (entry ?? {}) as Record<string, unknown>;
      const text = textOrNull(rec.text);
      if (!text) continue;
      const sourceIds = Array.isArray(rec.source_ids) ? rec.source_ids : [];
      const sources: OverviewSource[] = [];
      const seenSources = new Set<string>();
      for (const sid of sourceIds) {
        if (typeof sid !== "string" || seenSources.has(sid)) continue;
        const src = meetingById.get(sid);
        if (!src) continue;
        seenSources.add(sid);
        sources.push(src);
      }
      if (sources.length === 0) continue;
      sources.sort((a, b) => startOf(b) - startOf(a));
      const key = curatedItemKey(kind, text);
      if (seen.has(key) || dismissed.has(key)) continue;
      seen.add(key);
      out.push({ key, text, sources });
    }
    return out;
  } catch {
    return null;
  }
}

/** Count the names per meeting. Names compare in lower case. */
function countPeople(
  db: DatabaseSync,
  scope: readonly string[],
  meetings: readonly ScopeMeetingRow[],
): { name: string; meeting_count: number }[] {
  const perMeeting = new Map<string, Map<string, string>>();
  const add = (meetingId: string, name: string) => {
    const set = perMeeting.get(meetingId) ?? new Map<string, string>();
    const key = name.trim().toLowerCase();
    if (key && !set.has(key)) set.set(key, name.trim());
    perMeeting.set(meetingId, set);
  };
  const speakers = db
    .prepare(
      `SELECT sp.meeting_id, sp.display_name FROM meeting_speakers sp
         JOIN meetings m ON m.id = sp.meeting_id
        WHERE m.folder_id IN (SELECT value FROM json_each(?))
          AND sp.merged_into IS NULL
          AND sp.display_name IS NOT NULL AND sp.display_name <> ''`,
    )
    .all(JSON.stringify(scope)) as {
    meeting_id: string;
    display_name: string;
  }[];
  for (const s of speakers) add(s.meeting_id, s.display_name);
  for (const m of meetings) {
    for (const name of attendeeNames(m.calendar_attendees)) add(m.id, name);
  }
  const counts = new Map<string, { name: string; meeting_count: number }>();
  for (const names of perMeeting.values()) {
    for (const [key, name] of names) {
      const entry = counts.get(key) ?? { name, meeting_count: 0 };
      entry.meeting_count += 1;
      counts.set(key, entry);
    }
  }
  return [...counts.values()]
    .sort(
      (a, b) =>
        b.meeting_count - a.meeting_count || a.name.localeCompare(b.name),
    )
    .slice(0, OVERVIEW_PEOPLE_LIMIT);
}

/** The Overview of one folder, or null when the folder does not exist. */
export function buildFolderOverview(
  db: DatabaseSync,
  folderId: string,
): FolderOverview | null {
  const folder = db
    .prepare(
      `SELECT f.id, f.name, f.description, f.color, COUNT(m.id) AS meeting_count,
              MIN(m.started_at) AS first_meeting_at,
              MAX(m.started_at) AS last_meeting_at,
              COALESCE(SUM(m.duration_ms), 0) AS total_duration_ms,
              ${stageCountColumns}
         FROM meeting_folders f
         LEFT JOIN meetings m ON m.folder_id ${IN_SCOPE_OF_F}
        WHERE f.id = ? GROUP BY f.id`,
    )
    .get(folderId) as unknown as FolderRow | undefined;
  if (!folder) return null;

  // A parent folder includes the meetings of its children.
  const scope = folderScopeIds(db, folderId);
  const meetings = loadScopeMeetings(db, scope);
  const { decisions, actions, questions } = collectSummaryItems(meetings);
  const done = doneKeys(db, scope);
  const dismissedDecisions = dismissedKeys(db, scope, "decision");
  const dismissedQuestions = dismissedKeys(db, scope, "question");

  const rawDecisions = groupItems(decisions, false)
    .filter(
      (g) =>
        !g.keys.some((k) => dismissedDecisions.has(k)) &&
        !dismissedDecisions.has(curatedItemKey("decision", g.text)),
    )
    .map((g) => ({
      key: g.keys[0] as string,
      text: g.text,
      sources: g.sources,
    }));

  const rawQuestions = groupItems(questions, false)
    .filter(
      (g) =>
        !g.keys.some((k) => dismissedQuestions.has(k)) &&
        !dismissedQuestions.has(curatedItemKey("question", g.text)),
    )
    .map((g) => ({
      key: g.keys[0] as string,
      text: g.text,
      sources: g.sources,
    }));

  const meetingById = new Map<string, OverviewSource>(
    meetings.map((m) => [
      m.id,
      { meeting_id: m.id, title: m.title, started_at: m.started_at },
    ]),
  );

  const standingRow = db
    .prepare(
      "SELECT input_hash, decisions_json, questions_json, generated_at FROM folder_standing WHERE folder_id = ?",
    )
    .get(folderId) as
    | {
        input_hash: string;
        decisions_json: string | null;
        questions_json: string | null;
        generated_at: number;
      }
    | undefined;

  const curatedDecisions = standingRow
    ? parseCuratedList(
        standingRow.decisions_json,
        "decision",
        meetingById,
        dismissedDecisions,
      )
    : null;
  const curatedQuestions = standingRow
    ? parseCuratedList(
        standingRow.questions_json,
        "question",
        meetingById,
        dismissedQuestions,
      )
    : null;
  const hasCurated = curatedDecisions !== null && curatedQuestions !== null;
  const stale = standingRow
    ? buildStandingInput(db, folderId)?.hash !== standingRow.input_hash
    : false;

  const tags = db
    .prepare(
      `SELECT t.name, COUNT(DISTINCT mt.meeting_id) AS meeting_count
         FROM meeting_tags mt JOIN tags t ON t.id = mt.tag_id
         JOIN meetings m ON m.id = mt.meeting_id
        WHERE m.folder_id IN (SELECT value FROM json_each(?))
        GROUP BY t.id ORDER BY meeting_count DESC, t.name`,
    )
    .all(JSON.stringify(scope)) as { name: string; meeting_count: number }[];

  const newestFirst = [...meetings].reverse();
  const lastActivity = meetings.reduce<number | null>((best, m) => {
    const t = Math.max(m.started_at ?? 0, m.summary_created_at ?? 0);
    return t > (best ?? 0) ? t : best;
  }, null);

  return {
    folder: {
      id: folder.id,
      name: folder.name,
      description: folder.description,
      color: folder.color as FolderOverview["folder"]["color"],
    },
    counts: {
      meetings: folder.meeting_count,
      summarized: meetings.filter((m) => m.summary_json || m.markdown).length,
      total_duration_ms: folder.total_duration_ms,
      first_meeting_at: folder.first_meeting_at,
      last_meeting_at: folder.last_meeting_at,
      stage_counts: stageCountsOf(folder),
    },
    timeline: newestFirst.slice(0, OVERVIEW_TIMELINE_LIMIT).map((m) => ({
      meeting_id: m.id,
      title: m.title,
      started_at: m.started_at,
      duration_ms: m.duration_ms,
      gist:
        cutText(
          gistOf(parseSummary(m.summary_json), m.markdown) ?? "",
          OVERVIEW_GIST_CHARS,
        ) || null,
    })),
    decisions: hasCurated ? curatedDecisions : rawDecisions,
    action_items: groupItems(actions, true).map(
      (g): OverviewActionItem => ({
        key: g.keys[0] as string,
        text: g.text,
        owner: g.owner,
        due: g.due,
        done: g.keys.some((k) => done.has(k)),
        sources: g.sources,
      }),
    ),
    open_questions: hasCurated ? curatedQuestions : rawQuestions,
    people: countPeople(db, scope, meetings),
    tags,
    last_activity: lastActivity,
    curated: {
      active: hasCurated,
      generated_at: standingRow?.generated_at ?? null,
      stale,
      raw_counts: {
        decisions: rawDecisions.length,
        open_questions: rawQuestions.length,
      },
    },
  };
}

/**
 * Mark the action item with `key` done or open. The mark goes to the key of
 * the group and to every member key, so a later split of the group keeps it.
 * Each member key is stored on the folder of its own meeting, so a mark set
 * on a parent page for a meeting in a child folder goes to the child.
 * Returns false when no item of the folder (or of its children) has the key.
 */
export function setActionItemDone(
  db: DatabaseSync,
  folderId: string,
  key: string,
  isDone: boolean,
  now: number,
): boolean {
  const meetings = loadScopeMeetings(db, folderScopeIds(db, folderId));
  const actions = collectSummaryItems(meetings).actions;
  const group = groupItems(actions, true).find((g) => g.keys.includes(key));
  if (!group) return false;
  const folderOf = new Map(meetings.map((m) => [m.id, m.folder_id]));
  const keyFolder = new Map(
    actions.map((a) => [
      actionItemKey(a.source.meeting_id, a.text),
      folderOf.get(a.source.meeting_id) ?? folderId,
    ]),
  );
  const upsert = db.prepare(
    `INSERT INTO folder_action_item_state (folder_id, item_key, done, updated_at)
     VALUES (?, ?, ?, ?)
     ON CONFLICT(folder_id, item_key) DO UPDATE SET done = excluded.done,
       updated_at = excluded.updated_at`,
  );
  for (const k of group.keys) {
    upsert.run(keyFolder.get(k) ?? folderId, k, isDone ? 1 : 0, now);
  }
  return true;
}

/**
 * Dismiss or restore a decision or open question in a folder Overview. Matches
 * both raw summary items (saving every member key on its meeting's folder)
 * and curated items stored on `folder_standing` for `folderId`. Returns false
 * when no matching item exists.
 */
export function setOverviewItemDismissed(
  db: DatabaseSync,
  folderId: string,
  kind: OverviewItemKind,
  key: string,
  dismissed: boolean,
  now: number,
): boolean {
  const scope = folderScopeIds(db, folderId);
  const meetings = loadScopeMeetings(db, scope);
  const collected = collectSummaryItems(meetings);
  const rawList =
    kind === "decision" ? collected.decisions : collected.questions;
  const rawGroup = groupItems(rawList, false).find(
    (g) => g.keys.includes(key) || curatedItemKey(kind, g.text) === key,
  );

  const upsert = db.prepare(
    `INSERT INTO folder_item_dismissals (folder_id, kind, item_key, dismissed, updated_at)
     VALUES (?, ?, ?, ?, ?)
     ON CONFLICT(folder_id, kind, item_key) DO UPDATE SET dismissed = excluded.dismissed,
       updated_at = excluded.updated_at`,
  );

  if (rawGroup) {
    const folderOf = new Map(meetings.map((m) => [m.id, m.folder_id]));
    const keyFolder = new Map(
      rawList.map((item) => [
        actionItemKey(item.source.meeting_id, item.text),
        folderOf.get(item.source.meeting_id) ?? folderId,
      ]),
    );
    for (const k of rawGroup.keys) {
      upsert.run(keyFolder.get(k) ?? folderId, kind, k, dismissed ? 1 : 0, now);
    }
    return true;
  }

  // Check curated items on folder_standing.
  const standingRow = db
    .prepare(
      "SELECT decisions_json, questions_json FROM folder_standing WHERE folder_id = ?",
    )
    .get(folderId) as
    | { decisions_json: string | null; questions_json: string | null }
    | undefined;
  const json =
    kind === "decision"
      ? standingRow?.decisions_json
      : standingRow?.questions_json;
  if (json) {
    try {
      const parsed: unknown = JSON.parse(json);
      if (Array.isArray(parsed)) {
        const hit = parsed.some((entry) => {
          const text = textOrNull((entry as Record<string, unknown>)?.text);
          return text !== null && curatedItemKey(kind, text) === key;
        });
        if (hit) {
          upsert.run(folderId, kind, key, dismissed ? 1 : 0, now);
          return true;
        }
      }
    } catch {
      // Fall through to existing row check.
    }
  }

  // Allow restoring an already dismissed item directly by its stored key.
  const existing = db
    .prepare(
      "SELECT 1 FROM folder_item_dismissals WHERE folder_id = ? AND kind = ? AND item_key = ?",
    )
    .get(folderId, kind, key);
  if (existing) {
    upsert.run(folderId, kind, key, dismissed ? 1 : 0, now);
    return true;
  }

  return false;
}
