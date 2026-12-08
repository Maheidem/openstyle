/**
 * Pure logic of the Ask tab (specs/meeting-chat-agent.md section 11).
 * No React and no network here, so node vitest can test every rule.
 */
import {
  CHAT_QUESTION_MAX_CHARS,
  type ChatBlock,
  type ChatCite,
  type ChatMessage,
  type ChatProgress,
  type ChatResearch,
  type ChatScope,
  type ChatThread,
  type ChatTrace,
  type ChatWider,
} from "@openstyle/validations";

/** The first answer that takes longer than this shows the "warming" text. */
export const ASK_WARMING_AFTER_MS = 3000;

/** The longest thread title in the list, in characters. */
const THREAD_TITLE_MAX = 60;

/** Time as `mm:ss`. Minutes can pass 59 (`75:03`). A bad value gives `00:00`. */
export function formatTimestamp(ms: number): string {
  const total = Number.isFinite(ms) ? Math.max(0, Math.floor(ms / 1000)) : 0;
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

// ---------------------------------------------------------------------------
// Step trail
// ---------------------------------------------------------------------------

/** One part of the trail sentence. The UI writes the words with `t()`. */
export interface TraceSummaryPart {
  key:
    | "searched"
    | "readSummary"
    | "readTranscript"
    | "listed"
    | "meetings"
    | "mapReduce";
  count: number;
}

const TRACE_ORDER: TraceSummaryPart["key"][] = [
  "searched",
  "readSummary",
  "readTranscript",
  "listed",
  "meetings",
  "mapReduce",
];

/**
 * Count what the tools did in one turn. Search and list tools count the rows
 * they returned. Read tools count the calls. A part with no tool step is not
 * in the result.
 */
export function summarizeTrace(trace: ChatTrace | null): TraceSummaryPart[] {
  if (!trace) return [];
  const counts = new Map<TraceSummaryPart["key"], number>();
  const add = (key: TraceSummaryPart["key"], n: number): void => {
    counts.set(key, (counts.get(key) ?? 0) + n);
  };
  for (const step of trace.steps) {
    if (step.stage !== "tool") continue;
    switch (step.name) {
      case "search_chunks":
        add("searched", step.rows ?? 0);
        break;
      case "get_meeting_summary":
        add("readSummary", 1);
        break;
      case "get_transcript_window":
        add("readTranscript", 1);
        break;
      case "list_action_items":
      case "list_decisions_questions":
      case "list_people":
        add("listed", step.rows ?? 0);
        break;
      case "list_meetings":
        add("meetings", step.rows ?? 0);
        break;
      case "map_reduce":
        add("mapReduce", step.rows ?? 0);
        break;
      default:
        break;
    }
  }
  return TRACE_ORDER.filter((key) => counts.has(key)).map((key) => ({
    key,
    count: counts.get(key) ?? 0,
  }));
}

/**
 * The trail line under a research answer (spec 11.9.7 point 7). Built from the
 * fields of the trace; no model text. Null when the turn was not a research turn.
 */
export function researchTrail(trace: ChatTrace | null): ChatResearch | null {
  return trace?.research ?? null;
}

/** The leads that the line names as not found, cut to a short text each. */
export function notFoundLeads(r: ChatResearch, max = 3, chars = 60): string {
  return r.open_leads
    .slice(0, max)
    .map((l) => (l.length > chars ? `${l.slice(0, chars - 1).trimEnd()}…` : l))
    .join("; ");
}

// ---------------------------------------------------------------------------
// Cite chips
// ---------------------------------------------------------------------------

/** What a cite chip shows and says. */
export interface CiteView {
  label: string;
  /** `mm:ss`, or null for a summary or an item. */
  time: string | null;
  title: string | null;
}

export function citeView(cite: ChatCite): CiteView {
  const title = cite.title?.trim();
  return {
    label: cite.label,
    time: cite.start_ms === null ? null : formatTimestamp(cite.start_ms),
    title: title ? title : null,
  };
}

/** Map `ChatCite.kind` into a user-facing badge key. */
export function citeKindKey(
  kind: ChatCite["kind"],
): "transcript" | "summary" | "item" {
  if (kind === "summary") return "summary";
  if (kind === "item") return "item";
  return "transcript";
}

/** Human-readable latency badge (e.g. `1.4s`, `640ms`). */
export function formatLatency(ms: number | null | undefined): string | null {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms <= 0) return null;
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

/** Strip provider/server prefixes from a stored `model_id` for compact display. */
export function shortModelName(
  modelId: string | null | undefined,
): string | null {
  const raw = modelId?.trim();
  if (!raw) return null;
  const afterServer = raw.includes("::")
    ? raw.slice(raw.lastIndexOf("::") + 2)
    : raw;
  const parts = afterServer.split("/").filter(Boolean);
  return parts.at(-1) ?? afterServer;
}

/** Filter threads by title substring (case-insensitive). */
export function filterThreads(
  threads: readonly ChatThread[],
  query: string,
): ChatThread[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...threads];
  return threads.filter((t) => (t.title ?? "").toLowerCase().includes(q));
}

/** Last user prompt in a thread, used for the Regenerate action. */
export function lastUserPrompt(
  messages: readonly ChatMessage[],
): string | null {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m?.role === "user" && m.content.trim()) return m.content.trim();
  }
  return null;
}

// ---------------------------------------------------------------------------
// Scope (spec 11.6)
// ---------------------------------------------------------------------------

/** A key for a scope: the query key of its thread list and its remembered thread. */
export function scopeKey(scope: ChatScope): string {
  return scope.kind === "all" ? "all" : `${scope.kind}:${scope.id}`;
}

/** The scope of a thread. A thread with no meeting and no folder is scope A. */
export function scopeOfThread(thread: ChatThread): ChatScope {
  if (thread.meeting_id) return { kind: "meeting", id: thread.meeting_id };
  if (thread.folder_id) return { kind: "folder", id: thread.folder_id };
  return { kind: "all" };
}

/** The scopes are the same scope. */
export function sameScope(a: ChatScope, b: ChatScope): boolean {
  return scopeKey(a) === scopeKey(b);
}

/**
 * The wider scope that the last answer offers (spec 11.6.4): the not_found
 * block of the message, when it has `wider`. Only the last answer of a thread
 * can be widened, so the caller passes the last message.
 */
export function widerOffer(message: ChatMessage): ChatWider | null {
  for (const block of message.blocks) {
    if (block.kind === "not_found" && block.wider) return block.wider;
  }
  return null;
}

/**
 * The scope an answer searched, when it is not the scope of its thread (an
 * answer after a "search wider" click). null when the scope is the same, or
 * the message has no scope (a message of P1).
 */
export function widenedScope(
  message: ChatMessage,
  threadScope: ChatScope,
): ChatScope | null {
  const used = message.trace?.scope;
  if (!used || sameScope(used, threadScope)) return null;
  return used;
}

/** Where a click on a cite chip goes. */
export type CiteTarget =
  | { kind: "transcript"; startMs: number | null }
  | { kind: "summary" }
  | { kind: "meeting"; meetingId: string; startMs: number | null }
  | { kind: "removed" };

/**
 * Decide the target of a cite.
 * - A cite of another meeting opens that meeting. If the list of meetings is
 *   known and lacks it, the meeting is removed. A folder, an Ask page or a
 *   bubble has no "this meeting" (null): every cite opens its meeting.
 * - A summary or item cite of this meeting opens the Summary tab.
 * - Any other cite of this meeting opens the Transcript tab at `start_ms`.
 */
export function citeTarget(
  cite: ChatCite,
  thisMeetingId: string | null,
  knownMeetingIds: ReadonlySet<string> | null,
): CiteTarget {
  if (cite.meeting_id !== thisMeetingId) {
    if (knownMeetingIds && !knownMeetingIds.has(cite.meeting_id)) {
      return { kind: "removed" };
    }
    return {
      kind: "meeting",
      meetingId: cite.meeting_id,
      startMs: cite.start_ms,
    };
  }
  if (cite.kind === "summary" || cite.kind === "item") {
    return { kind: "summary" };
  }
  return { kind: "transcript", startMs: cite.start_ms };
}

/** The cites of a block, in the order of the labels. A label with no cite is skipped. */
export function citesForLabels(
  labels: readonly string[],
  cites: readonly ChatCite[],
): ChatCite[] {
  const byLabel = new Map(cites.map((c) => [c.label, c]));
  const out: ChatCite[] = [];
  for (const label of labels) {
    const cite = byLabel.get(label);
    if (cite && !out.includes(cite)) out.push(cite);
  }
  return out;
}

// ---------------------------------------------------------------------------
// Messages, threads, question
// ---------------------------------------------------------------------------

/**
 * The blocks to draw for an answer. An answer with no block but with text
 * shows the text as one markdown block.
 */
export function answerBlocks(message: ChatMessage): ChatBlock[] {
  if (message.blocks.length > 0) return message.blocks;
  if (message.content.trim() === "") return [];
  return [{ kind: "markdown", text: message.content, cites: [] }];
}

/** The body of a turn. "Answer anyway" adds `no_clarify` (D20). */
export type AskTurn = {
  question: string;
  no_clarify?: true;
  /** "Show all": the capped open-items list comes back in full (11.9.16). */
  show_all?: true;
};

/** A chip sends its `ask` as a new question of the same thread. */
export function clarifyPickTurn(ask: string): AskTurn {
  return { question: ask };
}

/** "Answer anyway": the first question again, with no clarifying question. */
export function clarifyAnywayTurn(question: string): AskTurn {
  return { question, no_clarify: true };
}

/** "Show all": the question of a capped list again, with `show_all`. */
export function showAllTurn(question: string): AskTurn {
  return { question, show_all: true };
}

/** The setting `chat_clarify`: a missing row means on. Only "false" turns it off. */
export function clarifyEnabled(raw: string | undefined): boolean {
  return raw !== "false";
}

/**
 * The title of a thread in the list: the first question, on one line, cut at
 * 60 characters. An empty title gives null and the UI writes a fallback.
 */
export function threadTitle(thread: ChatThread): string | null {
  const flat = (thread.title ?? "").replace(/\s+/g, " ").trim();
  if (flat === "") return null;
  return flat.length > THREAD_TITLE_MAX
    ? `${flat.slice(0, THREAD_TITLE_MAX - 1).trimEnd()}…`
    : flat;
}

/**
 * Add messages to a thread, once each. The reply of a question and a reload of
 * the thread can bring the same message (the tab may have left and come back
 * while the turn ran), so the merge is by id and keeps the order of the ids.
 */
export function mergeMessages(
  prev: readonly ChatMessage[],
  add: readonly ChatMessage[],
): ChatMessage[] {
  const byId = new Map<number, ChatMessage>();
  for (const m of [...prev, ...add]) byId.set(m.id, m);
  return [...byId.values()].sort((a, b) => a.id - b.id);
}

/**
 * A question to draw as its own bubble because the thread does not hold it
 * yet. The server saves the question at once, so a reload can already have it
 * as the last message. Then the bubble would show twice.
 */
export function unsavedQuestion(
  messages: readonly ChatMessage[],
  text: string | null,
): string | null {
  if (text === null) return null;
  const last = messages.at(-1);
  return last?.role === "user" && last.content.trim() === text.trim()
    ? null
    : text;
}

/**
 * The question of a turn that ended with no answer while no turn runs: the
 * turn failed while the tab was away, or the app closed during the turn.
 */
export function danglingQuestion(
  messages: readonly ChatMessage[],
  running: boolean,
): string | null {
  if (running) return null;
  const last = messages.at(-1);
  return last?.role === "user" ? last.content : null;
}

/**
 * The thread that each meeting showed last. The Ask tab unmounts when the user
 * leaves the meeting. This memory outlives the tab, so the same thread opens
 * again ("new" is an empty chat, null is the newest thread).
 */
const rememberedThread = new Map<string, string | null>();

/** `key` is `scopeKey(scope)`. */
export function readSelectedThread(key: string): string | null {
  return rememberedThread.get(key) ?? null;
}

export function rememberSelectedThread(
  key: string,
  selected: string | null,
): void {
  rememberedThread.set(key, selected);
}

export interface QuestionCheck {
  /** The text to send: trimmed. */
  text: string;
  ok: boolean;
  tooLong: boolean;
}

/** A question is valid when it has text and at most 1000 characters. */
export function checkQuestion(raw: string): QuestionCheck {
  const text = raw.trim();
  const tooLong = text.length > CHAT_QUESTION_MAX_CHARS;
  return { text, ok: text.length > 0 && !tooLong, tooLong };
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

export interface AskErrorView {
  /** Key under `meetings.ask.` */
  key:
    | "errOff"
    | "errNoModel"
    | "errProviderNotReady"
    | "errModelMissing"
    | "errBusy"
    | "errScope"
    | "errWiden"
    | "errFailed";
  /** The button under the message. */
  action: "settings" | "models" | "retry" | "none";
}

/**
 * Map the HTTP status and the `reason` of the server to a message. A status
 * of null means the request did not reach the server.
 */
export function askErrorView(
  status: number | null,
  reason: string | null,
): AskErrorView {
  if (status === 409) {
    switch (reason) {
      case "off":
        return { key: "errOff", action: "settings" };
      case "no_model":
        return { key: "errNoModel", action: "models" };
      case "provider_not_ready":
        return { key: "errProviderNotReady", action: "models" };
      case "model_missing":
        return { key: "errModelMissing", action: "models" };
      case "busy":
        return { key: "errBusy", action: "retry" };
      case "scope_missing":
        return { key: "errScope", action: "none" };
      case "widen_not_offered":
        return { key: "errWiden", action: "none" };
      default:
        break;
    }
  }
  return { key: "errFailed", action: "retry" };
}

/** The fixed words of a running turn's stage (D20, D21). The UI writes them with `t()`. */
export function progressKey(
  progress: ChatProgress | null | undefined,
): { key: string; count: number; vars: Record<string, number> } | null {
  if (!progress) return null;
  const count = progress.count ?? 0;
  if (progress.stage === "answering") {
    return { key: "meetings.ask.step.answering", count, vars: {} };
  }
  if (progress.stage === "thinking") {
    return { key: "meetings.ask.step.thinking", count, vars: {} };
  }
  if (progress.stage === "tool") {
    return { key: "meetings.ask.step.tool", count, vars: {} };
  }
  if (progress.stage === "researching") {
    // The key is plural on the number of leads: one lead has no "reason 1 of 1".
    const leads = progress.leads ?? 1;
    return {
      key: "meetings.ask.step.researching",
      count: leads,
      vars: {
        round: progress.iteration ?? 1,
        max: progress.max_iter ?? 1,
        lead: progress.lead_index ?? 1,
        leads,
      },
    };
  }
  return { key: `meetings.ask.step.${progress.stage}`, count, vars: {} };
}

/** Remove `[S1]` inline markers cleanly when copying an answer to the clipboard. */
export function stripCiteMarkersForCopy(markdown: string): string {
  return markdown
    .replace(/[ \t]*\[S\d+\](?!\()/giu, "")
    .replace(/[ \t]+([.,;:!?])/g, "$1")
    .trim();
}
