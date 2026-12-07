import type { DatabaseSync } from "node:sqlite";
import {
  type ChatMessage,
  type ChatTraceStep,
  SETTINGS_KEYS,
} from "@openstyle/validations";
import { estimatePromptTokens } from "../llm/token-budget.js";
import { folderScopeIds } from "../meetings/folders.js";
import { ftsSearch } from "../search/fts.js";
import {
  hitText as defaultHitText,
  retrieve as defaultRetrieve,
  type RetrievalHit,
  type RetrievalScope,
} from "../search/retrieve.js";
import {
  type ActionRegistry,
  buildActionRegistry,
  detectActionIntent,
  formatActionContext,
} from "./actions.js";
import { normalizeForMatch } from "./citations.js";
import { isoToRange, parseDates } from "./dates.js";
import { loadScopeItems } from "./items.js";
import type { ChatProfile } from "./profile.js";
import {
  formatClock,
  formatIsoDay,
  listMeetingSpeakerNames,
  listPeopleInScope,
  loadMeetingMeta,
  loadMeetingSummaryText,
  loadTranscriptBlocks,
  meetingSpeakersList,
  scopeMeetingIds,
  speakerResolver,
} from "./tools.js";
import { SourceMap, type TurnScope } from "./types.js";

export interface AskContextDeps {
  retrieve: typeof defaultRetrieve;
  hitText: typeof defaultHitText;
}

const defaultDeps: AskContextDeps = {
  retrieve: defaultRetrieve,
  hitText: defaultHitText,
};

export interface AskContext {
  scopeHeading: string;
  /** Static meeting/folder material placed in `system` (cached by MLX KV prefix cache). */
  staticContext: string;
  /** Per-question retrieved passages/items placed before the user question. */
  dynamicContext: string;
  sources: SourceMap;
  steps: ChatTraceStep[];
  /** Present when the question asks for a reversible write action. */
  actionRegistry: ActionRegistry | null;
}

const FOLLOWUP_REF_RE =
  /\b(that|this|it|they|them|those|these|isso|isto|esse|essa|disso|dele|dela|eso|esto|cela|ca|dies|das|questo|quello)\b|それ|これ/iu;

const FIRST_TURN_REF_RE =
  /\b(first|earlier|initial|original|back to|primeira|anterior|inicial|voltando)\b/iu;

const ITEMS_QUESTION_RE =
  /\b(actions?|tasks?|todos?|open|pending|decis[iío]|decid|taref|pend[eê]nc|abert|pergunt|questions?|status|stand|p[eé])/iu;

const DECISIONS_QUESTION_RE = /\b(decis[iío]|decid)/iu;

const STOP_WORDS = new Set(
  (
    "a an the of for in on at to is are was were be been do does did can could would should will " +
    "what whats who whom when where which how why and or but so if about with from " +
    "o a os as de da do dos das em no na nos nas um uma que e por para com qual quais quem como onde quando porque"
  ).split(" "),
);

function extractKeywords(text: string): string[] {
  return text
    .split(/[^\p{L}\p{N}-]+/u)
    .filter((w) => w.length > 2 && !STOP_WORDS.has(normalizeForMatch(w)));
}

/** Enrich short or referential follow-ups with keywords from prior user questions for retrieval only. */
export function enrichSearchQuery(
  question: string,
  history: readonly ChatMessage[],
): string {
  const trimmed = question.trim();
  const words = trimmed.split(/\s+/).filter(Boolean);
  const referencesFirst = FIRST_TURN_REF_RE.test(trimmed);
  const needsContext =
    words.length <= 10 || FOLLOWUP_REF_RE.test(trimmed) || referencesFirst;
  if (!needsContext) return trimmed;

  const priorUsers = history.filter(
    (m) => m.role === "user" && m.content.trim() !== trimmed,
  );
  if (priorUsers.length === 0) return trimmed;

  const collected: string[] = [];
  const seen = new Set<string>();
  const addFrom = (msg: ChatMessage | undefined, max: number) => {
    if (!msg) return;
    let added = 0;
    for (const kw of extractKeywords(msg.content)) {
      const k = normalizeForMatch(kw);
      if (!k || seen.has(k)) continue;
      seen.add(k);
      collected.push(kw);
      if (++added >= max) break;
    }
  };

  if (referencesFirst || priorUsers.length >= 2) {
    addFrom(priorUsers[0], 6);
  }
  addFrom(priorUsers.at(-1), 6);

  if (collected.length === 0) return trimmed;
  return `${trimmed} ${collected.slice(0, 12).join(" ")}`.slice(0, 320);
}

function cutChars(text: string, max: number): string {
  const clean = text.replace(/\s+/g, " ").trim();
  return clean.length <= max ? clean : `${clean.slice(0, max - 1)}…`;
}

function addSummaryToSources(
  db: DatabaseSync,
  sources: SourceMap,
  meetingId: string,
): { label: string; block: string } | null {
  const meta = loadMeetingMeta(db, meetingId);
  const sum = loadMeetingSummaryText(db, meetingId);
  if (!meta || !sum) return null;
  const existing = sources
    .all()
    .find((s) => s.kind === "summary" && s.meetingId === meetingId);
  const src =
    existing ??
    sources.add({
      kind: "summary",
      meetingId,
      title: meta.title,
      startedAt: meta.at,
      startMs: null,
      endMs: null,
      itemId: null,
      text: sum.text,
      citeText: sum.overview || sum.text.slice(0, 320),
    });
  const title = meta.title ?? "Untitled";
  const date = formatIsoDay(meta.at);
  return {
    label: src.label,
    block: `[${src.label}] Summary of "${title}"${date ? ` (${date})` : ""}:\n${sum.text}`,
  };
}

function segmentsForHit(
  db: DatabaseSync,
  hit: RetrievalHit,
): { startMs: number; text: string }[] {
  if (hit.kind !== "transcript") return [];
  const row = db
    .prepare("SELECT segment_ids FROM meeting_chunks WHERE id = ?")
    .get(hit.chunkId) as { segment_ids: string } | undefined;
  if (!row) return [];
  let ids: string[];
  try {
    ids = JSON.parse(row.segment_ids) as string[];
  } catch {
    return [];
  }
  if (!Array.isArray(ids) || ids.length === 0) return [];
  const nameOf = speakerResolver(db, hit.meetingId);
  const stmt = db.prepare(
    `SELECT start_ms, speaker_label, source, COALESCE(NULLIF(enhanced_text, ''), text, '') AS t
       FROM meeting_segments WHERE id = ?`,
  );
  const out: { startMs: number; text: string }[] = [];
  for (const id of ids) {
    const seg = stmt.get(id) as
      | {
          start_ms: number;
          speaker_label: string | null;
          source: string;
          t: string;
        }
      | undefined;
    const text = seg?.t?.replace(/\s+/g, " ").trim();
    if (!seg || !text) continue;
    const who = seg.speaker_label
      ? nameOf(seg.speaker_label)
      : seg.source === "mic"
        ? "Me"
        : "Them";
    out.push({ startMs: seg.start_ms, text: `${who}: ${text}` });
  }
  return out;
}

const HIT_TEXT_CHARS = 1200;

async function retrievePassages(args: {
  db: DatabaseSync;
  query: string;
  scope: RetrievalScope;
  k: number;
  signal: AbortSignal;
  deps: AskContextDeps;
}): Promise<{
  hits: {
    meetingId: string;
    kind: "transcript" | "summary";
    startMs: number | null;
    endMs: number | null;
    text: string;
    segments: { startMs: number; text: string }[];
  }[];
  mode: string;
}> {
  const { db, query, scope, k, signal, deps } = args;
  try {
    const res = await deps.retrieve({
      query: { kind: "text", text: query },
      scope,
      k,
      mode: "hybrid",
      rerank: { candidates: 24 },
      signal,
    });
    if (res.status === "ok" && res.hits.length > 0) {
      const hits: {
        meetingId: string;
        kind: "transcript" | "summary";
        startMs: number | null;
        endMs: number | null;
        text: string;
        segments: { startMs: number; text: string }[];
      }[] = [];
      for (const h of res.hits) {
        if (h.kind !== "transcript" && h.kind !== "summary") continue;
        const segments = segmentsForHit(db, h);
        const text =
          segments.length > 0
            ? segments
                .map((s) => s.text)
                .join("\n")
                .slice(0, HIT_TEXT_CHARS)
            : deps.hitText(h, HIT_TEXT_CHARS);
        if (!text.trim()) continue;
        hits.push({
          meetingId: h.meetingId,
          kind: h.kind,
          startMs: h.startMs,
          endMs: h.endMs,
          text,
          segments,
        });
      }
      if (hits.length > 0)
        return { hits, mode: `hybrid:${res.rerank ?? "ok"}` };
    }
  } catch (err) {
    if (signal.aborted) throw err;
  }

  // Fallback when semantic search is off or unavailable: direct FTS5 search.
  const folderKeys =
    scope.kind === "folder"
      ? scope.ownOnly
        ? [scope.folderId]
        : folderScopeIds(db, scope.folderId)
      : scope.kind === "unfiled"
        ? [""]
        : undefined;
  const ftsHits = ftsSearch(db, {
    text: query,
    ...(scope.kind === "meeting" ? { allowMeetingIds: [scope.meetingId] } : {}),
    ...(folderKeys ? { folderKeys } : {}),
    k,
  });
  const out: {
    meetingId: string;
    kind: "transcript" | "summary";
    startMs: number | null;
    endMs: number | null;
    text: string;
    segments: { startMs: number; text: string }[];
  }[] = [];
  for (const h of ftsHits) {
    if (h.kind !== "transcript" && h.kind !== "summary") continue;
    const pseudoHit: RetrievalHit = {
      chunkId: h.chunkId,
      meetingId: h.meetingId,
      score: 0,
      ordinal: h.ordinal,
      kind: h.kind,
      startMs: h.startMs,
      endMs: h.endMs,
    };
    const segments = segmentsForHit(db, pseudoHit);
    const text =
      segments.length > 0
        ? segments
            .map((s) => s.text)
            .join("\n")
            .slice(0, HIT_TEXT_CHARS)
        : deps.hitText(pseudoHit, HIT_TEXT_CHARS);
    if (!text.trim()) continue;
    out.push({
      meetingId: h.meetingId,
      kind: h.kind,
      startMs: h.startMs,
      endMs: h.endMs,
      text,
      segments,
    });
  }
  return { hits: out, mode: out.length > 0 ? "fts_fallback" : "none" };
}

function findMatchedPerson(
  question: string,
  people: readonly { name: string }[],
): string | null {
  const qNorm = normalizeForMatch(question);
  if (!qNorm) return null;
  const qTokens = new Set(qNorm.split(" "));
  for (const p of people) {
    const pNorm = normalizeForMatch(p.name);
    if (!pNorm) continue;
    if (qNorm.includes(pNorm)) return p.name;
    const parts = pNorm.split(" ").filter((t) => t.length >= 4);
    if (parts.some((t) => qTokens.has(t))) return p.name;
  }
  return null;
}

function appendScopeItemsBlocks(args: {
  db: DatabaseSync;
  scope: TurnScope;
  meetingIds: readonly string[];
  question: string;
  sources: SourceMap;
  pushDynamic: (block: string) => boolean;
}): void {
  const { db, scope, meetingIds, question, sources, pushDynamic } = args;
  if (meetingIds.length === 0) return;
  const matchedPerson = findMatchedPerson(
    question,
    listPeopleInScope(db, scope),
  );
  const asksDecisions = DECISIONS_QUESTION_RE.test(question);
  const isAll = scope.kind === "all";
  if (isAll && !matchedPerson && !ITEMS_QUESTION_RE.test(question)) return;

  const formatItemLine = (it: ReturnType<typeof loadScopeItems>[number]) => {
    const owner = it.owner ? ` (owner: ${it.owner})` : "";
    const due = it.due ? ` (due: ${it.due})` : "";
    const mtg = it.meetingTitle ? ` — ${it.meetingTitle}` : "";
    const body = `[${it.kind}] ${it.text}${owner}${due}${mtg}`;
    const src = sources.add({
      kind: "item",
      meetingId: it.meetingId,
      title: it.meetingTitle,
      startedAt: it.startedAt,
      startMs: null,
      endMs: null,
      itemId: null,
      text: body,
    });
    return `- [${src.label}] ${body}`;
  };

  if (asksDecisions) {
    const decisions = loadScopeItems(db, meetingIds, {
      kind: "decision",
      status: "all",
      limit: 30,
    });
    if (decisions.length > 0) {
      pushDynamic(
        `DECISIONS IN SCOPE:\n${decisions.map(formatItemLine).join("\n")}`,
      );
    }
  }

  const items = loadScopeItems(db, meetingIds, {
    status: "open",
    ...(matchedPerson ? { owner: matchedPerson } : {}),
    limit: 25,
  });
  if (items.length > 0) {
    const heading = matchedPerson
      ? `OPEN ITEMS FOR ${matchedPerson.toUpperCase()}:`
      : scope.kind === "folder"
        ? "OPEN ITEMS IN FOLDER:"
        : "OPEN ITEMS:";
    pushDynamic(`${heading}\n${items.map(formatItemLine).join("\n")}`);
  }
}

function appendDateRangeBlock(args: {
  db: DatabaseSync;
  meetingIds: readonly string[];
  question: string;
  now: number;
  sources: SourceMap;
  excludedIds?: ReadonlySet<string>;
  pushDynamic: (block: string) => boolean;
}): void {
  const { db, meetingIds, question, now, sources, excludedIds, pushDynamic } =
    args;
  if (meetingIds.length === 0) return;
  const parsed = parseDates(question, now);
  if (!parsed.dateFrom && !parsed.dateTo) return;
  const r = isoToRange(parsed.dateFrom, parsed.dateTo);
  if (!r) return;

  const rows = db
    .prepare(
      `SELECT id, title, COALESCE(started_at, created_at) AS at
         FROM meetings
        WHERE id IN (SELECT value FROM json_each(?))
          AND COALESCE(started_at, created_at) >= ?
          AND COALESCE(started_at, created_at) < ?
        ORDER BY COALESCE(started_at, created_at) DESC`,
    )
    .all(JSON.stringify(meetingIds), r.fromMs, r.toMs) as {
    id: string;
    title: string | null;
    at: number | null;
  }[];

  const rangeLabel = `${parsed.dateFrom ?? "..."} to ${parsed.dateTo ?? "..."}`;
  if (rows.length === 0) {
    pushDynamic(`MEETINGS IN DATE RANGE (${rangeLabel}): none (total 0).`);
    return;
  }

  const lines = rows.map((row) => {
    const existing = sources
      .all()
      .find((s) => s.kind === "summary" && s.meetingId === row.id);
    const src =
      existing ??
      sources.add({
        kind: "summary",
        meetingId: row.id,
        title: row.title,
        startedAt: row.at,
        startMs: null,
        endMs: null,
        itemId: null,
        text: `${formatIsoDay(row.at)} "${row.title ?? "Untitled"}"`,
      });
    return `- [${src.label}] ${formatIsoDay(row.at)} "${row.title ?? "Untitled"}"`;
  });
  pushDynamic(
    `MEETINGS IN DATE RANGE (${rangeLabel}, total ${rows.length}):\n${lines.join("\n")}`,
  );

  let summariesAdded = 0;
  for (const row of rows) {
    if (summariesAdded >= 4) break;
    if (excludedIds?.has(row.id)) continue;
    const added = addSummaryToSources(db, sources, row.id);
    if (!added) continue;
    if (!pushDynamic(added.block)) break;
    summariesAdded++;
  }
}

function appendHitBlock(
  db: DatabaseSync,
  sources: SourceMap,
  hit: {
    meetingId: string;
    kind: "transcript" | "summary";
    startMs: number | null;
    endMs: number | null;
    text: string;
    segments: { startMs: number; text: string }[];
  },
): string | null {
  const meta = loadMeetingMeta(db, hit.meetingId);
  if (!meta) return null;
  const src = sources.add({
    kind: hit.kind,
    meetingId: hit.meetingId,
    title: meta.title,
    startedAt: meta.at,
    startMs: hit.startMs,
    endMs: hit.endMs,
    itemId: null,
    text: hit.text,
  });
  if (hit.segments.length > 0) {
    sources.segments.set(src.label, hit.segments);
  }
  const date = formatIsoDay(meta.at);
  const when = hit.startMs !== null ? ` @${formatClock(hit.startMs)}` : "";
  return `[${src.label}] "${meta.title ?? "Untitled"}"${date ? ` (${date}${when})` : ""}:\n${hit.text}`;
}

type ScopeContextResult = Omit<AskContext, "actionRegistry">;

export async function buildAskContext(input: {
  db: DatabaseSync;
  scope: TurnScope;
  question: string;
  history: readonly ChatMessage[];
  profile: ChatProfile;
  now?: number;
  signal: AbortSignal;
  onStatus?: (stage: "reading" | "searching", detail?: string) => void;
  deps?: AskContextDeps;
}): Promise<AskContext> {
  const base = await buildScopeContext(input);
  if (!detectActionIntent(input.question, input.history)) {
    return { ...base, actionRegistry: null };
  }
  const actionRegistry = buildActionRegistry(
    input.db,
    input.scope,
    input.question,
  );
  const actionAppendix = formatActionContext(actionRegistry, {
    agentic: input.profile.mode === "agentic",
  });
  const dynamicContext = base.dynamicContext.trim()
    ? `${base.dynamicContext.trim()}\n\n${actionAppendix}`
    : actionAppendix;
  return {
    ...base,
    dynamicContext,
    actionRegistry,
  };
}

async function buildScopeContext(input: {
  db: DatabaseSync;
  scope: TurnScope;
  question: string;
  history: readonly ChatMessage[];
  profile: ChatProfile;
  now?: number;
  signal: AbortSignal;
  onStatus?: (stage: "reading" | "searching", detail?: string) => void;
  deps?: AskContextDeps;
}): Promise<ScopeContextResult> {
  const { db, scope, question, history, profile, signal, onStatus } = input;
  const deps = input.deps ?? defaultDeps;
  const now = input.now ?? Date.now();
  const sources = new SourceMap();
  const steps: ChatTraceStep[] = [];
  const searchQuery = enrichSearchQuery(question, history);

  // ---- 1. Single Meeting Scope ----
  if (scope.kind === "meeting" && scope.id) {
    const t0 = Date.now();
    onStatus?.("reading");
    const meta = loadMeetingMeta(db, scope.id);
    const title = meta?.title?.trim() || "Untitled meeting";
    const date = formatIsoDay(meta?.at ?? null);
    const folder = meta?.folderId
      ? (db
          .prepare("SELECT name, description FROM meeting_folders WHERE id = ?")
          .get(meta.folderId) as
          | { name: string; description: string | null }
          | undefined)
      : undefined;
    const speakers = listMeetingSpeakerNames(db, scope.id);
    const ownerRow = db
      .prepare("SELECT value FROM settings WHERE key = ?")
      .get(SETTINGS_KEYS.ownerName) as { value: string } | undefined;
    const ownerName = ownerRow?.value?.trim() || "";
    const attendees = meta?.calendarAttendees ?? [];
    const headerLines = [
      `Meeting: "${title}"${date ? ` (${date})` : ""}`,
      ...(meta?.durationMs
        ? [`Duration: ${Math.max(1, Math.round(meta.durationMs / 60_000))} min`]
        : []),
      ...(folder
        ? [
            `Folder: "${folder.name}"${folder.description ? ` — ${cutChars(folder.description, 240)}` : ""}`,
          ]
        : []),
      ...(ownerName ? [`Recording owner ("Me"): ${ownerName}`] : []),
      ...(attendees.length > 0
        ? [`Calendar attendees: ${attendees.join(", ")}`]
        : []),
      ...(speakers.length > 0 ? [`Participants: ${speakers.join(", ")}`] : []),
    ];

    const staticParts: string[] = [headerLines.join("\n")];
    const sumAdded = addSummaryToSources(db, sources, scope.id);
    if (sumAdded) staticParts.push(sumAdded.block);

    const blocks = loadTranscriptBlocks(db, scope.id);
    const summaryTokens = sumAdded ? estimatePromptTokens(sumAdded.block) : 0;
    const transcriptTokens = blocks.reduce(
      (n, b) => n + estimatePromptTokens(b.text) + 14,
      0,
    );

    let dynamicContext = "";
    if (
      blocks.length > 0 &&
      summaryTokens + transcriptTokens <= profile.staticTranscriptBudget
    ) {
      // Whole meeting fits comfortably: put all transcript blocks into static context
      // so MLX KV prefix cache reuses them across every follow-up turn.
      const renderedBlocks: string[] = [];
      for (const b of blocks) {
        const src = sources.add({
          kind: "transcript",
          meetingId: scope.id,
          title: meta?.title ?? null,
          startedAt: meta?.at ?? null,
          startMs: b.startMs,
          endMs: b.endMs,
          itemId: null,
          text: b.text,
        });
        sources.segments.set(src.label, b.segments);
        renderedBlocks.push(
          `[${src.label}] (${formatClock(b.startMs)})\n${b.text}`,
        );
      }
      staticParts.push(`FULL TRANSCRIPT:\n${renderedBlocks.join("\n\n")}`);
      steps.push({
        stage: "tool",
        name: "load_full_meeting",
        rows: blocks.length,
        ms: Date.now() - t0,
        note: `${summaryTokens + transcriptTokens} est. tokens`,
      });
    } else if (blocks.length > 0) {
      // Very long meeting: keep summary in static context, retrieve top passages for this turn.
      onStatus?.("searching", title);
      const tSearch = Date.now();
      const { hits, mode } = await retrievePassages({
        db,
        query: searchQuery,
        scope: { kind: "meeting", meetingId: scope.id },
        k: profile.retrieveK,
        signal,
        deps,
      });
      const dynBlocks: string[] = [];
      let dynTok = 0;
      for (const h of hits) {
        if (sumAdded && h.kind === "summary") continue;
        const rendered = appendHitBlock(db, sources, h);
        if (!rendered) continue;
        const cost = estimatePromptTokens(rendered);
        if (dynBlocks.length > 0 && dynTok + cost > profile.dynamicBudget)
          break;
        dynTok += cost;
        dynBlocks.push(rendered);
      }
      // If retrieval yielded nothing (e.g., not indexed yet), include opening + closing slices.
      if (dynBlocks.length === 0) {
        for (const b of [...blocks.slice(0, 4), ...blocks.slice(-4)]) {
          const src = sources.add({
            kind: "transcript",
            meetingId: scope.id,
            title: meta?.title ?? null,
            startedAt: meta?.at ?? null,
            startMs: b.startMs,
            endMs: b.endMs,
            itemId: null,
            text: b.text,
          });
          sources.segments.set(src.label, b.segments);
          const line = `[${src.label}] (${formatClock(b.startMs)})\n${b.text}`;
          const cost = estimatePromptTokens(line);
          if (dynBlocks.length > 0 && dynTok + cost > profile.dynamicBudget) {
            break;
          }
          dynTok += cost;
          dynBlocks.push(line);
        }
      }
      if (dynBlocks.length > 0) {
        dynamicContext = `RELEVANT TRANSCRIPT PASSAGES FOR THIS QUESTION:\n${dynBlocks.join("\n\n")}`;
      }
      steps.push({
        stage: "tool",
        name: "search_meeting",
        rows: dynBlocks.length,
        ms: Date.now() - tSearch,
        note: mode,
      });
    }

    return {
      scopeHeading: `Meeting "${title}"${date ? ` (${date})` : ""}`,
      staticContext: staticParts.join("\n\n"),
      dynamicContext,
      sources,
      steps,
    };
  }

  // ---- 2. Folder Scope (includes child folders) ----
  if (scope.kind === "folder" && scope.id) {
    const t0 = Date.now();
    onStatus?.("reading");
    const folder = db
      .prepare("SELECT name, description FROM meeting_folders WHERE id = ?")
      .get(scope.id) as
      | { name: string; description: string | null }
      | undefined;
    const folderName = folder?.name ?? "Folder";
    const meetingIds = scopeMeetingIds(db, scope);
    const newestIds = [...meetingIds].reverse();

    const staticParts: string[] = [
      `Folder "${folderName}" (${meetingIds.length} meetings)${folder?.description ? `\nDescription: ${folder.description}` : ""}`,
    ];

    const indexLines: string[] = [];
    const titleEntries: { id: string; normTitle: string; at: number | null }[] =
      [];
    for (const id of newestIds.slice(0, 40)) {
      const meta = loadMeetingMeta(db, id);
      if (!meta) continue;
      const sum = loadMeetingSummaryText(db, id);
      const speakers = meetingSpeakersList(db, id);
      const title = meta.title?.trim() || "Untitled";
      titleEntries.push({
        id,
        normTitle: normalizeForMatch(title),
        at: meta.at,
      });
      const overview = sum?.overview ? ` — ${cutChars(sum.overview, 140)}` : "";
      const who =
        speakers.length > 0 ? ` [${speakers.slice(0, 5).join(", ")}]` : "";
      indexLines.push(`- ${formatIsoDay(meta.at)} "${title}"${who}${overview}`);
    }
    if (indexLines.length > 0) {
      staticParts.push(
        `MEETINGS IN FOLDER (newest first):\n${indexLines.join("\n")}`,
      );
    }

    // Small folder: include full summaries directly in static context for instant prefix-cached answers.
    const includedSummaryIds = new Set<string>();
    if (newestIds.length > 0 && newestIds.length <= 10) {
      let sumTok = 0;
      const sumBlocks: string[] = [];
      for (const id of newestIds) {
        const added = addSummaryToSources(db, sources, id);
        if (!added) continue;
        const cost = estimatePromptTokens(added.block);
        if (sumTok + cost > profile.staticFolderBudget) break;
        sumTok += cost;
        sumBlocks.push(added.block);
        includedSummaryIds.add(id);
      }
      if (sumBlocks.length > 0) {
        staticParts.push(`MEETING SUMMARIES:\n${sumBlocks.join("\n\n")}`);
      }
    }

    onStatus?.("searching", folderName);
    const { hits, mode } = await retrievePassages({
      db,
      query: searchQuery,
      scope: { kind: "folder", folderId: scope.id },
      k: profile.retrieveK,
      signal,
      deps,
    });

    const dynParts: string[] = [];
    let dynTok = 0;
    const pushDynamic = (block: string): boolean => {
      const cost = estimatePromptTokens(block) + 2;
      if (dynParts.length > 0 && dynTok + cost > profile.dynamicBudget) {
        return false;
      }
      dynTok += cost;
      dynParts.push(block);
      return true;
    };

    for (const h of hits) {
      const rendered = appendHitBlock(db, sources, h);
      if (rendered && !pushDynamic(rendered)) break;
    }

    // Boost summaries matching a date range or named meeting/speaker in the question.
    appendDateRangeBlock({
      db,
      meetingIds,
      question,
      now,
      sources,
      excludedIds: includedSummaryIds,
      pushDynamic,
    });

    const qNorm = normalizeForMatch(question);
    const boostedIds: string[] = [];
    for (const entry of titleEntries) {
      if (includedSummaryIds.has(entry.id)) continue;
      const titleMatch =
        entry.normTitle.length >= 4 && qNorm.includes(entry.normTitle);
      if (titleMatch) boostedIds.push(entry.id);
    }

    // If neither search nor boosts added anything (e.g. search disabled), fall back to newest summaries.
    if (dynParts.length === 0 && boostedIds.length === 0) {
      for (const id of newestIds.slice(0, 4)) {
        if (!includedSummaryIds.has(id)) boostedIds.push(id);
      }
    }

    for (const id of boostedIds.slice(0, 4)) {
      const added = addSummaryToSources(db, sources, id);
      if (added && !pushDynamic(added.block)) break;
    }

    appendScopeItemsBlocks({
      db,
      scope,
      meetingIds,
      question,
      sources,
      pushDynamic,
    });

    steps.push({
      stage: "tool",
      name: "search_folder",
      rows: hits.length,
      ms: Date.now() - t0,
      note: mode,
    });

    return {
      scopeHeading: `Folder "${folderName}" (${meetingIds.length} meetings)`,
      staticContext: staticParts.join("\n\n"),
      dynamicContext: dynParts.join("\n\n"),
      sources,
      steps,
    };
  }

  // ---- 3. Everything (`all`) Scope ----
  const t0 = Date.now();
  onStatus?.("reading");
  const allMeetingIds = scopeMeetingIds(db, { kind: "all", id: null });
  const folders = db
    .prepare(
      `SELECT f.id, f.name, f.description, COUNT(m.id) AS n
         FROM meeting_folders f
         LEFT JOIN meetings m ON m.folder_id = f.id
        GROUP BY f.id
        ORDER BY f.name`,
    )
    .all() as {
    id: string;
    name: string;
    description: string | null;
    n: number;
  }[];

  const staticParts: string[] = [`Total meetings: ${allMeetingIds.length}`];
  if (folders.length > 0) {
    staticParts.push(
      `FOLDERS:\n${folders
        .map(
          (f) =>
            `- "${f.name}" (${f.n} meetings)${f.description ? `: ${cutChars(f.description, 120)}` : ""}`,
        )
        .join("\n")}`,
    );
  }

  const newestDesc = [...allMeetingIds].reverse();
  const newestAll = newestDesc.slice(0, 15);
  const recentLines: string[] = [];
  for (const id of newestAll) {
    const meta = loadMeetingMeta(db, id);
    if (!meta) continue;
    const sum = loadMeetingSummaryText(db, id);
    const overview = sum?.overview ? ` — ${cutChars(sum.overview, 110)}` : "";
    recentLines.push(
      `- ${formatIsoDay(meta.at)} "${meta.title ?? "Untitled"}"${overview}`,
    );
  }
  if (recentLines.length > 0) {
    staticParts.push(`RECENT MEETINGS:\n${recentLines.join("\n")}`);
  }
  if (newestDesc.length > 15) {
    const olderLines: string[] = [];
    for (const id of newestDesc.slice(15, 100)) {
      const meta = loadMeetingMeta(db, id);
      if (!meta) continue;
      olderLines.push(
        `- ${formatIsoDay(meta.at)} "${meta.title ?? "Untitled"}"`,
      );
    }
    if (olderLines.length > 0) {
      staticParts.push(`OLDER MEETINGS INDEX:\n${olderLines.join("\n")}`);
    }
  }

  onStatus?.("searching");
  const { hits, mode } = await retrievePassages({
    db,
    query: searchQuery,
    scope: { kind: "all" },
    k: profile.retrieveK,
    signal,
    deps,
  });

  const dynParts: string[] = [];
  let dynTok = 0;
  const pushDynamic = (block: string): boolean => {
    const cost = estimatePromptTokens(block) + 2;
    if (dynParts.length > 0 && dynTok + cost > profile.dynamicBudget) {
      return false;
    }
    dynTok += cost;
    dynParts.push(block);
    return true;
  };

  for (const h of hits) {
    const rendered = appendHitBlock(db, sources, h);
    if (rendered && !pushDynamic(rendered)) break;
  }

  // Folder/date/items boosts on global scope.
  const qNorm = normalizeForMatch(question);
  const matchedFolder = folders.find(
    (f) =>
      f.name.trim().length >= 3 && qNorm.includes(normalizeForMatch(f.name)),
  );
  if (matchedFolder) {
    const fIds = scopeMeetingIds(db, { kind: "folder", id: matchedFolder.id })
      .reverse()
      .slice(0, 3);
    for (const id of fIds) {
      const added = addSummaryToSources(db, sources, id);
      if (added && !pushDynamic(added.block)) break;
    }
  }

  appendDateRangeBlock({
    db,
    meetingIds: allMeetingIds,
    question,
    now,
    sources,
    pushDynamic,
  });

  appendScopeItemsBlocks({
    db,
    scope,
    meetingIds: allMeetingIds,
    question,
    sources,
    pushDynamic,
  });

  if (dynParts.length === 0) {
    for (const id of newestAll.slice(0, 4)) {
      const added = addSummaryToSources(db, sources, id);
      if (added && !pushDynamic(added.block)) break;
    }
  }

  // Note known people if few sources so the model knows participant context.
  const people = listPeopleInScope(db, scope).slice(0, 12);
  if (people.length > 0 && dynParts.length > 0) {
    pushDynamic(
      `FREQUENT PARTICIPANTS: ${people.map((p) => p.name).join(", ")}`,
    );
  }

  steps.push({
    stage: "tool",
    name: "search_all",
    rows: hits.length,
    ms: Date.now() - t0,
    note: mode,
  });

  return {
    scopeHeading: `All meetings (${allMeetingIds.length} meetings)`,
    staticContext: staticParts.join("\n\n"),
    dynamicContext: dynParts.join("\n\n"),
    sources,
    steps,
  };
}
