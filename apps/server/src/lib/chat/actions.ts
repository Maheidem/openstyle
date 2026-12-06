import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { errorMessage } from "@openstyle/utils";
import {
  type ChatActionPayload,
  type ChatActionProposalBlock,
  type ChatMessage,
  MAX_MEETING_TAGS,
  normalizeTagNames,
  SETTINGS_KEYS,
} from "@openstyle/validations";
import { emitAgentChange } from "../../mcp/emit.js";
import { withTransaction } from "../db.js";
import {
  actionItemKey,
  groupItems,
  parseSummary,
  type RawItem,
  setActionItemDone,
} from "../meetings/folder-overview.js";
import { folderParentId } from "../meetings/folders.js";
import { hasJob } from "../meetings/job-registry.js";
import { patchMeetingSpeaker } from "../meetings/speaker-names.js";
import { getMeetingTags, setMeetingTags } from "../meetings/tags.js";
import { moveMeetingIndex } from "../search/indexer.js";
import { notifyMeetingChanged } from "../search/notify.js";
import { normalizeForMatch } from "./citations.js";
import {
  doneActionKeys,
  formatIsoDay,
  formatRawSpeakerLabel,
  scopeMeetingIds,
} from "./tools.js";
import type { TurnScope } from "./types.js";

const MAX_MEETINGS_IN_REGISTRY = 15;
const MAX_ITEMS_IN_REGISTRY = 20;
const MAX_FOLDERS_IN_REGISTRY = 25;
const MAX_SPEAKERS_IN_REGISTRY = 12;
const MAX_PROPOSALS_PER_TURN = 5;

const ACTION_INTENT_RE =
  /\b(mark(?:ar)?|marca(?:r|da|do)?|conclu[ií](?:r|da|do)?|reabr(?:a|e|i|ir)?|finaliz(?:a|ar|e)|desmarc(?:a|ar|e)|check\s*off|uncheck|reopen|complete(?:d)?|set\s+.+\s+(?:as\s+)?(?:done|open)|tag(?:s|ged)?|untag|etiquet(?:a|ar|e)|rotul(?:a|ar|e)|mov(?:a|e|er)|arquiv(?:a|ar|e)|nova\s+pasta|new\s+folder|criar\s+pasta|create\s+folder|renome(?:a|ar|e|ia|ie)|rename|retitle|mud(?:a|e|ar)\s+(?:o\s+)?t[ií]tulo|alter(?:a|ar|e)\s+(?:o\s+)?t[ií]tulo|troc(?:a|ar|que)\s+(?:o\s+)?t[ií]tulo|change\s+(?:the\s+)?title|mescl(?:a|ar|e)|unir\s+.*(?:falantes?|speakers?)|merge\s+.*(?:speakers?|them\s*\d+|sp\d+)|speakers?(?:_\d+|\s*\d+)?|falantes?\s*\d+|them\s*\d+)\b/iu;

const COLLABORATIVE_ACTION_RE =
  /\b(defin(?:a|e|ir)|nome(?:ar|ia|ie)|identific(?:a|ar|que)|atribu(?:a|ir)|organiz(?:a|ar|e)|classific(?:a|ar|que)|categoriz(?:a|ar|e)|suger(?:e|ir)|sugir(?:a)|define|identify|name|assign|organize|classify|suggest)\b.*\b(speakers?|falantes?|participantes?|tags?|etiquetas?|pastas?|folders?|t[ií]tulos?|titles?|tarefas?|action\s+items?)\b/iu;

const FOLLOWUP_CONFIRM_RE =
  /\b(sim|pode|aplica(?:r|e)?|atualiz(?:a|e|ar)|faz|fa[cç]a|confirma(?:r|e)?|executa(?:r|e)?|yes|apply|update|do\s+it|go\s+ahead|confirm)\b/iu;

const HISTORY_ACTION_TOPIC_RE =
  /\b(speakers?|falantes?|participantes?|tags?|etiquetas?|pastas?|folders?|t[ií]tulos?|titles?|renome|rename|merge|mescl|marcar|them\s+\d+|speaker_\d+|openstyle-action)\b/iu;

const WRITE_CUE_STOP_RE =
  /^(a|an|the|of|for|in|on|at|to|and|or|o|a|os|as|de|da|do|em|no|na|e|para|com|que|um|uma)$/i;

export interface ActionMeetingEntry {
  alias: string;
  id: string;
  title: string | null;
  startedAt: number | null;
  folderId: string | null;
  folderName: string | null;
  tags: string[];
}

export interface ActionItemEntry {
  alias: string;
  folderId: string;
  itemKey: string;
  task: string;
  owner: string | null;
  done: boolean;
  meetingId: string;
  meetingTitle: string | null;
  meetingAlias: string;
}

export interface ActionFolderEntry {
  alias: string;
  id: string;
  name: string;
  parentId: string | null;
  path: string;
}

export interface ActionSpeakerEntry {
  alias: string;
  meetingId: string;
  meetingTitle: string | null;
  meetingAlias: string;
  label: string;
  displayName: string | null;
  mergedInto: string | null;
  quote: string | null;
}

export interface ActionRegistry {
  meetings: ActionMeetingEntry[];
  actionItems: ActionItemEntry[];
  folders: ActionFolderEntry[];
  speakers: ActionSpeakerEntry[];
  hasUnfiledActionItems: boolean;
}

/** Detect whether the user's message asks to perform or identify/prepare one of the supported reversible mutations. */
export function detectActionIntent(
  question: string,
  history: readonly ChatMessage[] = [],
): boolean {
  const q = question.trim();
  if (!q) return false;
  if (ACTION_INTENT_RE.test(q) || COLLABORATIVE_ACTION_RE.test(q)) return true;
  if (
    /\b(adicion|remov|coloc|tira|tirar|tir[ae]|add|apply|update)\b.*\b(tags?|etiquet|pasta|folder|t[ií]tulo|title|nome|name|falantes?|speakers?|item|tarefa)\b/iu.test(
      q,
    )
  ) {
    return true;
  }
  if (FOLLOWUP_CONFIRM_RE.test(q) && history.length > 0) {
    const recent = history.slice(-2);
    if (
      recent.some(
        (m) =>
          HISTORY_ACTION_TOPIC_RE.test(m.content) ||
          m.blocks.some((b) => b.kind === "action_proposal"),
      )
    ) {
      return true;
    }
  }
  return false;
}

function questionTokens(question: string): string[] {
  return normalizeForMatch(question)
    .split(/\s+/)
    .filter((w) => w.length > 2 && !WRITE_CUE_STOP_RE.test(w));
}

function folderMapFromDb(
  db: DatabaseSync,
): Map<string, { id: string; name: string; parent_id: string | null }> {
  const rows = db
    .prepare(
      "SELECT id, name, parent_id FROM meeting_folders ORDER BY name COLLATE NOCASE, id",
    )
    .all() as { id: string; name: string; parent_id: string | null }[];
  return new Map(rows.map((r) => [r.id, r]));
}

function folderPathOf(
  id: string,
  byId: ReadonlyMap<
    string,
    { id: string; name: string; parent_id: string | null }
  >,
): string {
  const f = byId.get(id);
  if (!f) return "";
  if (f.parent_id) {
    const parent = byId.get(f.parent_id);
    if (parent) return `${parent.name} / ${f.name}`;
  }
  return f.name;
}

/** Build a compact, short-aliased registry (`M#`, `A#`, `F#`, `SP#`) for action proposals. */
export function buildActionRegistry(
  db: DatabaseSync,
  scope: TurnScope,
  question: string,
): ActionRegistry {
  const ids = scopeMeetingIds(db, scope);
  const folderById = folderMapFromDb(db);

  const folders: ActionFolderEntry[] = [...folderById.values()]
    .slice(0, MAX_FOLDERS_IN_REGISTRY)
    .map((f, idx) => ({
      alias: `F${idx + 1}`,
      id: f.id,
      name: f.name,
      parentId: f.parent_id,
      path: folderPathOf(f.id, folderById),
    }));

  if (ids.length === 0) {
    return {
      meetings: [],
      actionItems: [],
      folders,
      speakers: [],
      hasUnfiledActionItems: false,
    };
  }

  const rawMeetings = db
    .prepare(
      `SELECT id, title, folder_id, COALESCE(started_at, created_at) AS at
         FROM meetings
        WHERE id IN (SELECT value FROM json_each(?))
        ORDER BY COALESCE(started_at, created_at) DESC`,
    )
    .all(JSON.stringify(ids)) as {
    id: string;
    title: string | null;
    folder_id: string | null;
    at: number | null;
  }[];

  const tokens = questionTokens(question);
  const scored = rawMeetings.map((m, idx) => {
    const titleNorm = normalizeForMatch(m.title ?? "");
    let score = 0;
    for (const tok of tokens) {
      if (titleNorm.includes(tok)) score += 10;
    }
    if (scope.kind === "meeting" && m.id === scope.id) score += 1000;
    return { m, idx, score };
  });
  scored.sort((a, b) => b.score - a.score || a.idx - b.idx);

  const selectedMeetings = scored
    .slice(0, MAX_MEETINGS_IN_REGISTRY)
    .map((s) => s.m);

  const meetings: ActionMeetingEntry[] = selectedMeetings.map((m, idx) => ({
    alias: `M${idx + 1}`,
    id: m.id,
    title: m.title,
    startedAt: m.at,
    folderId: m.folder_id,
    folderName: m.folder_id
      ? (folderById.get(m.folder_id)?.name ?? null)
      : null,
    tags: getMeetingTags(m.id, db),
  }));
  const meetingAliasById = new Map(meetings.map((m) => [m.id, m.alias]));

  // Action items: only filed meetings can hold marks in `folder_action_item_state` (folder_id NOT NULL).
  const actionItems: ActionItemEntry[] = [];
  let hasUnfiledActionItems = false;

  const summaryRows = db
    .prepare(
      `SELECT m.id, m.title, m.folder_id, COALESCE(m.started_at, m.created_at) AS at, s.summary_json
         FROM meetings m
         JOIN meeting_summaries s ON s.meeting_id = m.id
        WHERE m.id IN (SELECT value FROM json_each(?))
        ORDER BY COALESCE(m.started_at, m.created_at) ASC`,
    )
    .all(JSON.stringify(selectedMeetings.map((m) => m.id))) as {
    id: string;
    title: string | null;
    folder_id: string | null;
    at: number | null;
    summary_json: string | null;
  }[];

  const byFolder = new Map<
    string,
    { raw: RawItem[]; meetingFolder: Map<string, string> }
  >();

  for (const r of summaryRows) {
    const parsed = parseSummary(r.summary_json);
    if (!parsed || parsed.actionItems.length === 0) continue;
    if (!r.folder_id) {
      hasUnfiledActionItems = true;
      continue;
    }
    const bucket = byFolder.get(r.folder_id) ?? {
      raw: [],
      meetingFolder: new Map<string, string>(),
    };
    bucket.meetingFolder.set(r.id, r.folder_id);
    for (const a of parsed.actionItems) {
      bucket.raw.push({
        text: a.task,
        owner: a.owner ?? null,
        due: a.due ?? null,
        source: {
          meeting_id: r.id,
          title: r.title,
          started_at: r.at,
        },
      });
    }
    byFolder.set(r.folder_id, bucket);
  }

  for (const [fId, bucket] of byFolder) {
    const doneSet = doneActionKeys(db, fId);
    const grouped = groupItems(bucket.raw, true);
    for (const g of grouped) {
      if (actionItems.length >= MAX_ITEMS_IN_REGISTRY) break;
      const src = g.sources[0];
      if (!src) continue;
      const key = actionItemKey(src.meeting_id, g.text);
      const isDone = g.keys.some((k) => doneSet.has(k));
      actionItems.push({
        alias: `A${actionItems.length + 1}`,
        folderId: fId,
        itemKey: key,
        task: g.text,
        owner: g.owner,
        done: isDone,
        meetingId: src.meeting_id,
        meetingTitle: src.title,
        meetingAlias: meetingAliasById.get(src.meeting_id) ?? "M1",
      });
    }
  }

  // Score action items matching question tokens first while preserving alias clarity.
  if (tokens.length > 0 && actionItems.length > 1) {
    actionItems.sort((a, b) => {
      const aNorm = normalizeForMatch(`${a.task} ${a.owner ?? ""}`);
      const bNorm = normalizeForMatch(`${b.task} ${b.owner ?? ""}`);
      const sa = tokens.reduce((n, t) => n + (aNorm.includes(t) ? 1 : 0), 0);
      const sb = tokens.reduce((n, t) => n + (bNorm.includes(t) ? 1 : 0), 0);
      return sb - sa;
    });
    actionItems.forEach((item, idx) => {
      item.alias = `A${idx + 1}`;
    });
  }

  const speakerMeetings =
    scope.kind === "meeting" ? meetings.slice(0, 1) : meetings.slice(0, 3);
  const speakers: ActionSpeakerEntry[] = [];
  for (const m of speakerMeetings) {
    const segRows = db
      .prepare(
        `SELECT speaker_label AS label,
                (SELECT COALESCE(s2.enhanced_text, s2.text) FROM meeting_segments s2
                  WHERE s2.meeting_id = meeting_segments.meeting_id
                    AND s2.source = 'system' AND s2.speaker_label = meeting_segments.speaker_label
                  ORDER BY LENGTH(COALESCE(s2.enhanced_text, s2.text)) DESC LIMIT 1) AS quote
           FROM meeting_segments
          WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL
          GROUP BY speaker_label
          ORDER BY MIN(start_ms), speaker_label`,
      )
      .all(m.id) as { label: string; quote: string | null }[];
    const spRows = db
      .prepare(
        "SELECT speaker_label, display_name, merged_into FROM meeting_speakers WHERE meeting_id = ?",
      )
      .all(m.id) as {
      speaker_label: string;
      display_name: string | null;
      merged_into: string | null;
    }[];
    const spByLabel = new Map(spRows.map((r) => [r.speaker_label, r]));
    for (const seg of segRows) {
      if (speakers.length >= MAX_SPEAKERS_IN_REGISTRY) break;
      const metaSp = spByLabel.get(seg.label);
      speakers.push({
        alias: `SP${speakers.length + 1}`,
        meetingId: m.id,
        meetingTitle: m.title,
        meetingAlias: m.alias,
        label: seg.label,
        displayName: metaSp?.display_name ?? null,
        mergedInto: metaSp?.merged_into ?? null,
        quote: seg.quote ? seg.quote.replace(/\s+/g, " ").slice(0, 80) : null,
      });
    }
  }

  return {
    meetings,
    actionItems,
    folders,
    speakers,
    hasUnfiledActionItems,
  };
}

/** Compact dynamic prompt appendix listing available short aliases and exact fence syntax. */
export function formatActionContext(
  registry: ActionRegistry,
  opts: { agentic?: boolean } = {},
): string {
  const lines: string[] = ["AVAILABLE WRITE TARGETS (use exact short IDs):"];

  if (registry.meetings.length > 0) {
    lines.push("Meetings:");
    for (const m of registry.meetings) {
      const date = formatIsoDay(m.startedAt);
      const folderPart = m.folderName ? `folder: "${m.folderName}"` : "unfiled";
      const tagPart = m.tags.length > 0 ? `, tags: [${m.tags.join(", ")}]` : "";
      lines.push(
        `- ${m.alias}: "${m.title ?? "Untitled"}"${date ? ` (${date})` : ""} [${folderPart}${tagPart}]`,
      );
    }
  }

  if (registry.actionItems.length > 0) {
    lines.push("Action items:");
    for (const a of registry.actionItems) {
      const owner = a.owner ? ` (owner: ${a.owner})` : "";
      lines.push(
        `- ${a.alias}: [${a.done ? "done" : "open"}] "${a.task}"${owner} [from ${a.meetingAlias}]`,
      );
    }
  } else if (registry.hasUnfiledActionItems) {
    lines.push(
      "Action items: none toggleable because unfiled meetings cannot store done marks (propose moving the meeting to a folder first).",
    );
  }

  if (registry.folders.length > 0) {
    lines.push("Folders:");
    for (const f of registry.folders) {
      lines.push(`- ${f.alias}: "${f.path}"`);
    }
  }

  if (registry.speakers.length > 0) {
    lines.push("Speakers:");
    for (const s of registry.speakers) {
      const displayRaw = formatRawSpeakerLabel(s.label);
      const labelText =
        displayRaw !== s.label ? `${displayRaw} (label: ${s.label})` : s.label;
      const named = s.displayName ? ` -> "${s.displayName}"` : " (unnamed)";
      const merged = s.mergedInto ? ` [merged into ${s.mergedInto}]` : "";
      const sample = !s.displayName && s.quote ? ` — quote: "${s.quote}"` : "";
      lines.push(
        `- ${s.alias}: ${labelText}${named}${merged}${sample} [in ${s.meetingAlias}]`,
      );
    }
  }

  lines.push(
    "",
    "ACTION PROPOSALS (safe — user must confirm Apply unless project auto-allow is on):",
    "When the user asks to perform OR help define/identify/organize any of these 5 changes (for example identifying/naming speakers, tagging, moving to folders, renaming, or completing action items), explain concisely in the user's language AND emit one confirmation proposal per confident change so the UI shows 1-click Apply cards.",
    ...(opts.agentic
      ? [
          "You may call `propose_action` OR append fenced `openstyle-action` blocks using ONLY these exact JSON schemas and short IDs (M#, A#, F#, SP#). Copy exact tag names, titles, folder names, and person names verbatim:",
        ]
      : [
          "Append one fenced block per change using ONLY these exact JSON schemas and short IDs (M#, A#, F#, SP#). Copy exact tag names, titles, folder names, and person names verbatim:",
        ]),
    '- Mark/reopen action item (set "done":true to complete, or "done":false to reopen): ```openstyle-action\n{"type":"set_action_item_done","item":"A1","done":true}\n``` OR ```openstyle-action\n{"type":"set_action_item_done","item":"A2","done":false}\n```',
    '- Add/remove tags on a meeting: ```openstyle-action\n{"type":"set_meeting_tags","meeting":"M1","add":["tag_to_add"],"remove":[]}\n```',
    '- Move meeting(s) to folder F1 (or create new folder, or folder: null to unfile): ```openstyle-action\n{"type":"move_meeting","meetings":["M1"],"folder":"F1"}\n``` OR ```openstyle-action\n{"type":"move_meeting","meetings":["M1"],"create_folder":"Folder Name"}\n```',
    '- Rename meeting: ```openstyle-action\n{"type":"rename_meeting","meeting":"M1","title":"New Title"}\n```',
    '- Rename or merge speaker: ```openstyle-action\n{"type":"rename_speaker","speaker":"SP1","name":"Full Name"}\n``` OR ```openstyle-action\n{"type":"rename_speaker","speaker":"SP2","merge_into":"SP1"}\n```',
    "Rules: Never delete meetings or folders (say clearly that deletion is not supported in Ask). Never invent IDs not listed above; if you are genuinely unsure which speaker or target a change applies to, explain what is ambiguous without guessing an ID.",
  );

  return lines.join("\n");
}

const OPEN_FENCE_RE = /^[ \t]{0,3}```openstyle-action\b/i;
const CLOSE_FENCE_RE = /^[ \t]{0,3}```\s*$/;
const POTENTIAL_PREFIX_RE = /^[ \t]{0,3}`{1,3}[a-z-]*$/i;

/**
 * Stateful streaming filter that withholds ```` ```openstyle-action ... ``` ````
 * blocks from live `delta` events while passing ordinary prose & code blocks
 * through with zero extra buffering latency.
 */
export function createActionFenceFilter(): {
  push: (chunk: string) => string;
  flush: () => string;
} {
  let pendingLine = "";
  let inActionFence = false;

  const processCompletedLine = (lineWithNewline: string): string => {
    const trimmedLine = lineWithNewline.replace(/\r?\n$/, "");
    if (inActionFence) {
      if (CLOSE_FENCE_RE.test(trimmedLine)) {
        inActionFence = false;
      }
      return "";
    }
    if (OPEN_FENCE_RE.test(trimmedLine)) {
      inActionFence = true;
      return "";
    }
    return lineWithNewline;
  };

  return {
    push(chunk: string): string {
      if (!chunk) return "";
      let out = "";
      let buf = pendingLine + chunk;
      pendingLine = "";

      while (buf.length > 0) {
        const nl = buf.indexOf("\n");
        if (nl >= 0) {
          const line = buf.slice(0, nl + 1);
          buf = buf.slice(nl + 1);
          out += processCompletedLine(line);
          continue;
        }
        // Incomplete trailing line:
        if (inActionFence) {
          pendingLine = buf;
          break;
        }
        // Only buffer if this incomplete line could still become ```openstyle-action.
        if (POTENTIAL_PREFIX_RE.test(buf) && buf.length <= 24) {
          pendingLine = buf;
          break;
        }
        out += buf;
        buf = "";
      }

      return out;
    },
    flush(): string {
      if (!pendingLine) return "";
      const rest = pendingLine;
      pendingLine = "";
      if (inActionFence) {
        inActionFence = false;
        return "";
      }
      return rest;
    },
  };
}

function projectFolderForMeeting(
  db: DatabaseSync,
  meetingId: string,
): { id: string | null; name: string | null } {
  const row = db
    .prepare(
      `SELECT m.folder_id, f.name AS folder_name
         FROM meetings m LEFT JOIN meeting_folders f ON f.id = m.folder_id
        WHERE m.id = ?`,
    )
    .get(meetingId) as
    | { folder_id: string | null; folder_name: string | null }
    | undefined;
  return { id: row?.folder_id ?? null, name: row?.folder_name ?? null };
}

function resolveProjectContext(
  db: DatabaseSync,
  scope: TurnScope,
  meetingId: string | null,
  fallbackFolder?: { id: string | null; name: string | null },
): { id: string | null; name: string | null } {
  if (scope.kind === "folder" && scope.id) {
    const f = db
      .prepare("SELECT id, name FROM meeting_folders WHERE id = ?")
      .get(scope.id) as { id: string; name: string } | undefined;
    if (f) return { id: f.id, name: f.name };
  }
  if (meetingId) {
    const mFolder = projectFolderForMeeting(db, meetingId);
    if (mFolder.id) return mFolder;
  }
  if (fallbackFolder?.id) {
    return fallbackFolder;
  }
  return { id: null, name: null };
}

function resolveMeetingRef(
  ref: unknown,
  registry: ActionRegistry,
  allowedIds: ReadonlySet<string>,
  db: DatabaseSync,
): { id: string; title: string | null } | null {
  if (typeof ref !== "string" || !ref.trim()) return null;
  const trimmed = ref.trim();
  const byAlias = registry.meetings.find(
    (m) => m.alias.toLowerCase() === trimmed.toLowerCase(),
  );
  if (byAlias && allowedIds.has(byAlias.id)) {
    return { id: byAlias.id, title: byAlias.title };
  }
  if (allowedIds.has(trimmed)) {
    const row = db
      .prepare("SELECT id, title FROM meetings WHERE id = ?")
      .get(trimmed) as { id: string; title: string | null } | undefined;
    if (row) return row;
  }
  const norm = normalizeForMatch(trimmed);
  const byTitle = registry.meetings.find(
    (m) =>
      m.title && normalizeForMatch(m.title) === norm && allowedIds.has(m.id),
  );
  return byTitle ? { id: byTitle.id, title: byTitle.title } : null;
}

function resolveFolderRef(
  ref: unknown,
  registry: ActionRegistry,
  db: DatabaseSync,
): { id: string; name: string } | null {
  if (typeof ref !== "string" || !ref.trim()) return null;
  const trimmed = ref.trim();
  const byAlias = registry.folders.find(
    (f) => f.alias.toLowerCase() === trimmed.toLowerCase(),
  );
  if (byAlias) return { id: byAlias.id, name: byAlias.name };
  const row = db
    .prepare("SELECT id, name FROM meeting_folders WHERE id = ?")
    .get(trimmed) as { id: string; name: string } | undefined;
  if (row) return row;
  const norm = normalizeForMatch(trimmed);
  const byName = registry.folders.find(
    (f) =>
      normalizeForMatch(f.name) === norm || normalizeForMatch(f.path) === norm,
  );
  if (byName) return { id: byName.id, name: byName.name };
  return null;
}

function resolveSpeakerRef(
  ref: unknown,
  registry: ActionRegistry,
  meetingHintId?: string,
): ActionSpeakerEntry | null {
  if (typeof ref !== "string" || !ref.trim()) return null;
  const trimmed = ref.trim();
  const byAlias = registry.speakers.find(
    (s) => s.alias.toLowerCase() === trimmed.toLowerCase(),
  );
  if (byAlias) return byAlias;
  const norm = normalizeForMatch(trimmed);
  const strippedUiPrefix = trimmed
    .replace(/^(?:them|speaker|falante)\s+/i, "")
    .trim()
    .toLowerCase();
  const pool = meetingHintId
    ? registry.speakers.filter((s) => s.meetingId === meetingHintId)
    : registry.speakers;
  return (
    pool.find(
      (s) =>
        s.label.toLowerCase() === trimmed.toLowerCase() ||
        formatRawSpeakerLabel(s.label).toLowerCase() ===
          trimmed.toLowerCase() ||
        s.label.toLowerCase() === strippedUiPrefix ||
        (s.displayName !== null && normalizeForMatch(s.displayName) === norm),
    ) ?? null
  );
}

function summarizeAction(action: ChatActionPayload): string {
  switch (action.type) {
    case "set_action_item_done":
      return `${action.done ? "Mark done" : "Reopen"}: "${action.task}"`;
    case "set_meeting_tags": {
      const parts: string[] = [];
      if (action.add.length > 0) parts.push(`+${action.add.join(", +")}`);
      if (action.remove.length > 0) {
        parts.push(`-${action.remove.join(", -")}`);
      }
      return `Tags (${action.meeting_title ?? "Untitled"}): ${parts.join(" ")}`;
    }
    case "move_meeting": {
      const target =
        action.create_folder_name ?? action.folder_name ?? "Unfiled";
      return `Move ${action.meeting_ids.length} meeting(s) -> ${target}`;
    }
    case "rename_meeting":
      return `Rename "${action.current_title ?? "Untitled"}" -> "${action.new_title}"`;
    case "rename_speaker": {
      const from = action.current_name ?? action.speaker_label;
      if (action.merged_into) {
        const into = action.merged_into_name ?? action.merged_into;
        return `Merge speaker "${from}" -> "${into}"`;
      }
      return `Rename speaker "${from}" -> "${action.display_name ?? ""}"`;
    }
  }
}

export type ResolveProposalResult =
  | { ok: true; proposal: ChatActionProposalBlock }
  | { ok: false; error: string };

/** Validate and resolve a raw proposal object (from fenced output or `propose_action` tool). */
export function resolveRawActionProposal(
  raw: unknown,
  registry: ActionRegistry,
  db: DatabaseSync,
  scope: TurnScope,
): ResolveProposalResult {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { ok: false, error: "Action payload must be an object." };
  }
  const obj = raw as Record<string, unknown>;
  const type = typeof obj.type === "string" ? obj.type.trim() : "";
  const allowedIds = new Set(scopeMeetingIds(db, scope));

  if (type === "set_action_item_done") {
    const itemRef = obj.item ?? obj.item_key ?? obj.alias;
    if (typeof itemRef !== "string" || !itemRef.trim()) {
      return { ok: false, error: "Missing action item reference (e.g. A1)." };
    }
    const trimmed = itemRef.trim();
    const item =
      registry.actionItems.find(
        (a) => a.alias.toLowerCase() === trimmed.toLowerCase(),
      ) ?? registry.actionItems.find((a) => a.itemKey === trimmed);
    if (!item || !allowedIds.has(item.meetingId)) {
      return {
        ok: false,
        error: `Action item "${trimmed}" not found or cannot be toggled here.`,
      };
    }
    const done = typeof obj.done === "boolean" ? obj.done : true;
    const action: ChatActionPayload = {
      type: "set_action_item_done",
      folder_id: item.folderId,
      item_key: item.itemKey,
      task: item.task,
      done,
      meeting_id: item.meetingId,
      meeting_title: item.meetingTitle,
    };
    const project = resolveProjectContext(db, scope, item.meetingId, {
      id: item.folderId,
      name: null,
    });
    return {
      ok: true,
      proposal: {
        kind: "action_proposal",
        id: randomUUID(),
        action,
        summary: summarizeAction(action),
        status: "pending",
        project_folder_id: project.id,
        project_folder_name: project.name,
      },
    };
  }

  if (type === "set_meeting_tags") {
    const meetingRef =
      obj.meeting ??
      obj.meeting_id ??
      (scope.kind === "meeting" ? scope.id : null);
    const meeting = resolveMeetingRef(meetingRef, registry, allowedIds, db);
    if (!meeting) {
      return {
        ok: false,
        error: "Meeting not found or outside the current scope.",
      };
    }
    const addRaw = Array.isArray(obj.add)
      ? obj.add.filter((v): v is string => typeof v === "string")
      : [];
    const removeRaw = Array.isArray(obj.remove)
      ? obj.remove.filter((v): v is string => typeof v === "string")
      : [];
    const add = normalizeTagNames(addRaw);
    const remove = normalizeTagNames(removeRaw);
    if (add.length === 0 && remove.length === 0) {
      return { ok: false, error: "Specify at least one tag to add or remove." };
    }
    const action: ChatActionPayload = {
      type: "set_meeting_tags",
      meeting_id: meeting.id,
      meeting_title: meeting.title,
      add,
      remove,
    };
    const project = resolveProjectContext(db, scope, meeting.id);
    return {
      ok: true,
      proposal: {
        kind: "action_proposal",
        id: randomUUID(),
        action,
        summary: summarizeAction(action),
        status: "pending",
        project_folder_id: project.id,
        project_folder_name: project.name,
      },
    };
  }

  if (type === "move_meeting") {
    const rawRefs = Array.isArray(obj.meetings)
      ? obj.meetings
      : obj.meeting !== undefined
        ? [obj.meeting]
        : obj.meeting_id !== undefined
          ? [obj.meeting_id]
          : scope.kind === "meeting" && scope.id
            ? [scope.id]
            : [];
    const resolvedMeetings: { id: string; title: string | null }[] = [];
    const seenIds = new Set<string>();
    for (const r of rawRefs) {
      const m = resolveMeetingRef(r, registry, allowedIds, db);
      if (m && !seenIds.has(m.id)) {
        seenIds.add(m.id);
        resolvedMeetings.push(m);
      }
    }
    if (resolvedMeetings.length === 0) {
      return {
        ok: false,
        error: "No valid meetings in scope found to move.",
      };
    }

    const createName =
      typeof obj.create_folder === "string" && obj.create_folder.trim()
        ? obj.create_folder.trim()
        : typeof obj.create_folder_name === "string" &&
            obj.create_folder_name.trim()
          ? obj.create_folder_name.trim()
          : null;
    if (createName && (createName.includes("/") || createName.length > 80)) {
      return {
        ok: false,
        error: 'New folder name must not contain "/" and must be <= 80 chars.',
      };
    }

    let folderId: string | null = null;
    let folderName: string | null = null;
    let finalCreateName: string | null = null;

    if (createName) {
      const existing = resolveFolderRef(createName, registry, db);
      if (existing) {
        folderId = existing.id;
        folderName = existing.name;
      } else {
        finalCreateName = createName;
        folderName = createName;
      }
    } else if (
      obj.folder === null ||
      obj.folder === "null" ||
      obj.folder === "unfiled" ||
      obj.folder_id === null
    ) {
      folderId = null;
      folderName = null;
    } else {
      const fRef = obj.folder ?? obj.folder_id;
      const resolvedFolder = resolveFolderRef(fRef, registry, db);
      if (!resolvedFolder) {
        return {
          ok: false,
          error: "Target folder not found (use F# or provide create_folder).",
        };
      }
      folderId = resolvedFolder.id;
      folderName = resolvedFolder.name;
    }

    const action: ChatActionPayload = {
      type: "move_meeting",
      meeting_ids: resolvedMeetings.map((m) => m.id),
      meeting_titles: resolvedMeetings.map((m) => m.title ?? "Untitled"),
      folder_id: folderId,
      folder_name: folderName,
      create_folder_name: finalCreateName,
    };
    const project = resolveProjectContext(
      db,
      scope,
      resolvedMeetings[0]?.id ?? null,
      folderId ? { id: folderId, name: folderName } : undefined,
    );
    return {
      ok: true,
      proposal: {
        kind: "action_proposal",
        id: randomUUID(),
        action,
        summary: summarizeAction(action),
        status: "pending",
        project_folder_id: project.id,
        project_folder_name: project.name,
      },
    };
  }

  if (type === "rename_meeting") {
    const meetingRef =
      obj.meeting ??
      obj.meeting_id ??
      (scope.kind === "meeting" ? scope.id : null);
    const meeting = resolveMeetingRef(meetingRef, registry, allowedIds, db);
    if (!meeting) {
      return {
        ok: false,
        error: "Meeting not found or outside the current scope.",
      };
    }
    const rawTitle = obj.title ?? obj.new_title;
    const newTitle = typeof rawTitle === "string" ? rawTitle.trim() : "";
    if (!newTitle || newTitle.length > 512) {
      return { ok: false, error: "New meeting title must be 1..512 chars." };
    }
    const action: ChatActionPayload = {
      type: "rename_meeting",
      meeting_id: meeting.id,
      current_title: meeting.title,
      new_title: newTitle,
    };
    const project = resolveProjectContext(db, scope, meeting.id);
    return {
      ok: true,
      proposal: {
        kind: "action_proposal",
        id: randomUUID(),
        action,
        summary: summarizeAction(action),
        status: "pending",
        project_folder_id: project.id,
        project_folder_name: project.name,
      },
    };
  }

  if (type === "rename_speaker") {
    const meetingHint =
      typeof obj.meeting === "string" || typeof obj.meeting_id === "string"
        ? (resolveMeetingRef(
            obj.meeting ?? obj.meeting_id,
            registry,
            allowedIds,
            db,
          )?.id ?? undefined)
        : undefined;
    const spRef = obj.speaker ?? obj.speaker_label;
    const speaker = resolveSpeakerRef(spRef, registry, meetingHint);
    if (!speaker || !allowedIds.has(speaker.meetingId)) {
      return {
        ok: false,
        error: "Speaker not found or outside the current scope.",
      };
    }

    const rawName = obj.name ?? obj.display_name;
    const displayName =
      typeof rawName === "string" && rawName.trim() ? rawName.trim() : null;
    if (displayName && displayName.length > 120) {
      return { ok: false, error: "Speaker name must be <= 120 chars." };
    }

    const rawMerge = obj.merge_into ?? obj.merged_into;
    let mergeTarget: ActionSpeakerEntry | null = null;
    if (typeof rawMerge === "string" && rawMerge.trim()) {
      mergeTarget = resolveSpeakerRef(rawMerge, registry, speaker.meetingId);
      if (!mergeTarget || mergeTarget.meetingId !== speaker.meetingId) {
        return {
          ok: false,
          error: "Merge target speaker not found in the same meeting.",
        };
      }
      if (mergeTarget.label === speaker.label) {
        return { ok: false, error: "A speaker cannot merge into itself." };
      }
    }

    if (!displayName && !mergeTarget) {
      return {
        ok: false,
        error: "Specify name and/or merge_into for the speaker.",
      };
    }

    const action: ChatActionPayload = {
      type: "rename_speaker",
      meeting_id: speaker.meetingId,
      meeting_title: speaker.meetingTitle,
      speaker_label: speaker.label,
      current_name: speaker.displayName,
      display_name: displayName,
      merged_into: mergeTarget?.label ?? null,
      merged_into_name: mergeTarget?.displayName ?? mergeTarget?.label ?? null,
    };
    const project = resolveProjectContext(db, scope, speaker.meetingId);
    return {
      ok: true,
      proposal: {
        kind: "action_proposal",
        id: randomUUID(),
        action,
        summary: summarizeAction(action),
        status: "pending",
        project_folder_id: project.id,
        project_folder_name: project.name,
      },
    };
  }

  return {
    ok: false,
    error: `Unsupported action type "${type || "unknown"}".`,
  };
}

function proposalSignature(p: ChatActionProposalBlock): string {
  return JSON.stringify(p.action);
}

/** Deduplicate identical proposals and cap per turn. */
export function dedupeProposals(
  proposals: readonly ChatActionProposalBlock[],
): ChatActionProposalBlock[] {
  const seen = new Set<string>();
  const out: ChatActionProposalBlock[] = [];
  for (const p of proposals) {
    const sig = proposalSignature(p);
    if (seen.has(sig)) continue;
    seen.add(sig);
    out.push(p);
    if (out.length >= MAX_PROPOSALS_PER_TURN) break;
  }
  return out;
}

const FENCED_ACTION_RE =
  /^[ \t]{0,3}```openstyle-action\b[^\r\n]*\r?\n([\s\S]*?)^[ \t]{0,3}```\s*(?:\r?\n)?/gim;

/** Strip fenced `openstyle-action` blocks from model output and resolve valid proposals. */
export function extractActionProposals(
  rawText: string,
  registry: ActionRegistry | null,
  db: DatabaseSync,
  scope: TurnScope,
): { cleanedText: string; proposals: ChatActionProposalBlock[] } {
  const proposals: ChatActionProposalBlock[] = [];
  const cleanedText = rawText
    .replace(FENCED_ACTION_RE, (_full, body: string) => {
      if (!registry) return "";
      try {
        const parsed: unknown = JSON.parse(body.trim());
        const items = Array.isArray(parsed) ? parsed : [parsed];
        for (const item of items) {
          const res = resolveRawActionProposal(item, registry, db, scope);
          if (res.ok) proposals.push(res.proposal);
        }
      } catch {
        // Malformed model JSON fence is stripped silently from prose.
      }
      return "";
    })
    .replace(/\n{3,}/g, "\n\n")
    .trim();

  return {
    cleanedText,
    proposals: dedupeProposals(proposals),
  };
}

/** Read the persisted list of auto-allowed project folder IDs. */
export function readAutoAllowFolders(db: DatabaseSync): string[] {
  const row = db
    .prepare("SELECT value FROM settings WHERE key = ?")
    .get(SETTINGS_KEYS.chatAutoAllowFolders) as { value: string } | undefined;
  if (!row?.value) return [];
  try {
    const parsed: unknown = JSON.parse(row.value);
    return Array.isArray(parsed)
      ? parsed.filter((v): v is string => typeof v === "string" && v.length > 0)
      : [];
  } catch {
    return [];
  }
}

/** True when `folderId` or its parent folder is in `chat_auto_allow_folders`. */
export function isFolderAutoAllowed(
  db: DatabaseSync,
  folderId: string | null | undefined,
): boolean {
  if (!folderId) return false;
  const allowed = readAutoAllowFolders(db);
  if (allowed.length === 0) return false;
  const set = new Set(allowed);
  if (set.has(folderId)) return true;
  const parent = folderParentId(db, folderId);
  return parent !== null && parent !== undefined && set.has(parent);
}

/** Persist a folder ID into `chat_auto_allow_folders` and notify live clients. */
export function addAutoAllowFolder(db: DatabaseSync, folderId: string): void {
  const exists = db
    .prepare("SELECT 1 FROM meeting_folders WHERE id = ?")
    .get(folderId);
  if (!exists) throw new Error("Folder not found");
  const current = readAutoAllowFolders(db);
  if (current.includes(folderId)) return;
  const next = [...current, folderId];
  db.prepare(
    `INSERT INTO settings (key, value, updated_at) VALUES (?, ?, ?)
     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
  ).run(SETTINGS_KEYS.chatAutoAllowFolders, JSON.stringify(next), Date.now());
  emitAgentChange({
    kind: "setting",
    keys: [SETTINGS_KEYS.chatAutoAllowFolders],
  });
}

function assertMeetingsIdle(meetingIds: readonly string[]): void {
  for (const id of meetingIds) {
    if (hasJob(id)) {
      throw new Error("A transcription or AI job is running on this meeting");
    }
  }
}

/** Execute one validated action proposal against SQLite and notify UI listeners. */
export function executeChatAction(
  db: DatabaseSync,
  proposal: ChatActionProposalBlock,
  now = Date.now(),
): void {
  const action = proposal.action;
  switch (action.type) {
    case "set_action_item_done": {
      assertMeetingsIdle([action.meeting_id]);
      const ok = setActionItemDone(
        db,
        action.folder_id,
        action.item_key,
        action.done,
        now,
      );
      if (!ok) {
        throw new Error("Action item was not found in this folder");
      }
      emitAgentChange({ kind: "folder", ids: [action.folder_id] });
      return;
    }

    case "set_meeting_tags": {
      assertMeetingsIdle([action.meeting_id]);
      const meeting = db
        .prepare("SELECT id FROM meetings WHERE id = ?")
        .get(action.meeting_id);
      if (!meeting) throw new Error("Meeting not found");
      const current = getMeetingTags(action.meeting_id, db);
      const removeSet = new Set(normalizeTagNames(action.remove));
      const kept = current.filter((t) => !removeSet.has(t));
      const additions = normalizeTagNames(action.add).filter(
        (t) => !kept.includes(t),
      );
      const next = [...kept, ...additions].slice(0, MAX_MEETING_TAGS);
      setMeetingTags(action.meeting_id, next, db);
      emitAgentChange({ kind: "meeting", ids: [action.meeting_id] });
      return;
    }

    case "move_meeting": {
      assertMeetingsIdle(action.meeting_ids);
      let createdFolderId: string | null = null;
      const ids = [...new Set(action.meeting_ids)];

      withTransaction(db, () => {
        let targetFolderId = action.folder_id;
        if (action.create_folder_name) {
          const name = action.create_folder_name.trim();
          const topRows = db
            .prepare(
              "SELECT id, name FROM meeting_folders WHERE COALESCE(parent_id, '') = ''",
            )
            .all() as { id: string; name: string }[];
          const existing = topRows.find(
            (r) => r.name.toLowerCase() === name.toLowerCase(),
          );
          if (existing) {
            targetFolderId = existing.id;
          } else {
            const newId = randomUUID();
            db.prepare(
              `INSERT INTO meeting_folders (id, name, description, color, parent_id, created_at, updated_at)
               VALUES (?, ?, NULL, NULL, NULL, ?, ?)`,
            ).run(newId, name, now, now);
            targetFolderId = newId;
            createdFolderId = newId;
          }
        } else if (targetFolderId !== null) {
          const folderRow = db
            .prepare("SELECT id FROM meeting_folders WHERE id = ?")
            .get(targetFolderId);
          if (!folderRow) throw new Error("Target folder not found");
        }

        const slots = ids.map(() => "?").join(", ");
        const found = db
          .prepare(`SELECT id FROM meetings WHERE id IN (${slots})`)
          .all(...ids);
        if (found.length !== ids.length) {
          throw new Error("Meeting not found");
        }
        db.prepare(
          `UPDATE meetings SET folder_id = ? WHERE id IN (${slots})`,
        ).run(targetFolderId, ...ids);
        for (const id of ids) {
          try {
            moveMeetingIndex(db, id, targetFolderId ?? "");
          } catch (err) {
            // Re-throw only non-missing-vec0 errors if needed, else ignore when search is inactive.
            const msg = errorMessage(err);
            if (!msg.includes("no such table")) throw err;
          }
        }
      });

      if (createdFolderId) {
        emitAgentChange({ kind: "folder", ids: [createdFolderId] });
      }
      emitAgentChange({ kind: "meeting", ids });
      return;
    }

    case "rename_meeting": {
      assertMeetingsIdle([action.meeting_id]);
      const meeting = db
        .prepare("SELECT id FROM meetings WHERE id = ?")
        .get(action.meeting_id);
      if (!meeting) throw new Error("Meeting not found");
      const title = action.new_title.trim();
      if (!title) throw new Error("Meeting title cannot be empty");
      db.prepare("UPDATE meetings SET title = ? WHERE id = ?").run(
        title,
        action.meeting_id,
      );
      notifyMeetingChanged(action.meeting_id);
      emitAgentChange({ kind: "meeting", ids: [action.meeting_id] });
      return;
    }

    case "rename_speaker": {
      assertMeetingsIdle([action.meeting_id]);
      const res = patchMeetingSpeaker(
        db,
        action.meeting_id,
        action.speaker_label,
        {
          ...(action.display_name !== undefined
            ? { displayName: action.display_name }
            : {}),
          ...(action.merged_into !== undefined
            ? { mergedInto: action.merged_into }
            : {}),
        },
        now,
      );
      if (!res.ok) throw new Error(res.error);
      notifyMeetingChanged(action.meeting_id);
      emitAgentChange({ kind: "meeting", ids: [action.meeting_id] });
      return;
    }
  }
}
