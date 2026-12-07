import { createHash } from "node:crypto";
import type { OverviewSource } from "@openstyle/validations";
import { cutText, markdownParts } from "./folder-description.js";
import { sameItem } from "./workflow/schemas.js";

/** Characters of the gist of one meeting, at most. */
export const OVERVIEW_GIST_CHARS = 160;

/** One list entry of one summary, before grouping. */
export interface RawItem {
  text: string;
  owner: string | null;
  due: string | null;
  source: OverviewSource;
}

export interface ParsedSummary {
  overview: string;
  keyPoints: string[];
  decisions: string[];
  actionItems: { task: string; owner: string | null; due: string | null }[];
  openQuestions: string[];
}

export interface StoredCuratedItem {
  text: string;
  source_ids: string[];
}

/** Lower case, single spaces. The key and the same-text test use it. */
export function normalizeItemText(text: string): string {
  return text.replace(/\s+/g, " ").trim().toLowerCase();
}

/**
 * The key of one item: 16 hex characters of SHA-256 over the meeting id and
 * the normalized text.
 */
export function actionItemKey(meetingId: string, task: string): string {
  return createHash("sha256")
    .update(`${meetingId}\n${normalizeItemText(task)}`)
    .digest("hex")
    .slice(0, 16);
}

/**
 * The key of a folder-level curated decision or open question: 16 hex
 * characters of SHA-256 over the kind and normalized text.
 */
export function curatedItemKey(
  kind: "decision" | "question",
  text: string,
): string {
  return createHash("sha256")
    .update(`curated\n${kind}\n${normalizeItemText(text)}`)
    .digest("hex")
    .slice(0, 16);
}

/** The numbers of a text, sorted. `sameItem` drops short words, so "force 6"
 * and "force 7" look the same to it. */
function numbersOf(text: string): string {
  return (text.match(/\d+(?:[.,]\d+)?/g) ?? []).sort().join(" ");
}

/** `sameItem`, and the two texts hold the same numbers. */
export function sameOverviewItem(a: string, b: string): boolean {
  return sameItem(a, b) && numbersOf(a) === numbersOf(b);
}

/** Two owners or two dues agree when one is absent or both are the same text. */
const agree = (a: string | null, b: string | null) =>
  a === null || b === null || normalizeItemText(a) === normalizeItemText(b);

export interface ItemGroup {
  /** The oldest wording. */
  text: string;
  /** The owner and due of the newest member that has one. */
  owner: string | null;
  due: string | null;
  /** Newest first. */
  sources: OverviewSource[];
  /** The keys of the members, oldest first. */
  keys: string[];
}

const startOf = (s: OverviewSource) => s.started_at ?? 0;

/**
 * Group the entries that say the same thing (`sameItem`). `items` must be
 * ordered from the oldest meeting to the newest. An entry joins the first
 * group whose oldest text it matches. With `byOwner`, the owner and the due
 * must also agree. Groups come back newest first, by their newest source (a
 * tie: the group that started later).
 */
export function groupItems(
  items: readonly RawItem[],
  byOwner: boolean,
): ItemGroup[] {
  const groups: ItemGroup[] = [];
  for (const item of items) {
    const key = actionItemKey(item.source.meeting_id, item.text);
    const group = groups.find(
      (g) =>
        sameOverviewItem(g.text, item.text) &&
        (!byOwner || (agree(g.owner, item.owner) && agree(g.due, item.due))),
    );
    if (!group) {
      groups.push({
        text: item.text,
        owner: item.owner,
        due: item.due,
        sources: [item.source],
        keys: [key],
      });
      continue;
    }
    // Later items are newer, so their owner and due win.
    group.owner = item.owner ?? group.owner;
    group.due = item.due ?? group.due;
    if (!group.sources.some((s) => s.meeting_id === item.source.meeting_id)) {
      group.sources.push(item.source);
    }
    if (!group.keys.includes(key)) group.keys.push(key);
  }
  for (const g of groups) g.sources.sort((a, b) => startOf(b) - startOf(a));
  // A tie goes to the group that started later.
  return groups
    .reverse()
    .sort(
      (a, b) =>
        startOf(b.sources[0] as OverviewSource) -
        startOf(a.sources[0] as OverviewSource),
    );
}

const strings = (v: unknown): string[] =>
  Array.isArray(v)
    ? v.filter((x): x is string => typeof x === "string" && x.trim() !== "")
    : [];

const textOrNull = (v: unknown): string | null =>
  typeof v === "string" && v.trim() !== "" ? v.trim() : null;

/** The lists of a stored summary object, or null when the JSON is not one. */
export function parseSummary(json: string | null): ParsedSummary | null {
  if (!json) return null;
  try {
    const s: unknown = JSON.parse(json);
    if (typeof s !== "object" || s === null) return null;
    const o = s as Record<string, unknown>;
    const items = Array.isArray(o.actionItems) ? o.actionItems : [];
    return {
      overview: typeof o.overview === "string" ? o.overview.trim() : "",
      keyPoints: strings(o.keyPoints),
      decisions: strings(o.decisions),
      actionItems: items.flatMap((a) => {
        const r = (a ?? {}) as Record<string, unknown>;
        const task = textOrNull(r.task);
        return task
          ? [{ task, owner: textOrNull(r.owner), due: textOrNull(r.due) }]
          : [];
      }),
      openQuestions: strings(o.openQuestions),
    };
  } catch {
    return null;
  }
}

/** The first sentence of a text. */
function firstSentence(text: string): string {
  const m = text.match(/^.*?[.!?。](?=\s|$)/su);
  return (m ? m[0] : text).trim();
}

/**
 * One line for the timeline: the first sentence of the overview, else the
 * first key point, else the first text line of a markdown-only summary.
 */
export function gistOf(
  summary: ParsedSummary | null,
  markdown: string | null,
): string | null {
  const fromMarkdown = !summary && markdown ? markdownParts(markdown)[0] : "";
  const text =
    (summary?.overview ? firstSentence(summary.overview) : "") ||
    summary?.keyPoints[0] ||
    fromMarkdown ||
    "";
  const line = text.replace(/\s+/g, " ").trim();
  return line ? cutText(line, OVERVIEW_GIST_CHARS) : null;
}

/** Collect raw decisions, action items, and open questions from ordered meetings. */
export function collectSummaryItems(
  meetings: readonly {
    id: string;
    title: string | null;
    started_at: number | null;
    summary_json: string | null;
  }[],
) {
  const decisions: RawItem[] = [];
  const actions: RawItem[] = [];
  const questions: RawItem[] = [];
  for (const m of meetings) {
    const summary = parseSummary(m.summary_json);
    if (!summary) continue;
    const source: OverviewSource = {
      meeting_id: m.id,
      title: m.title,
      started_at: m.started_at,
    };
    for (const text of summary.decisions) {
      decisions.push({ text, owner: null, due: null, source });
    }
    for (const a of summary.actionItems) {
      actions.push({ text: a.task, owner: a.owner, due: a.due, source });
    }
    for (const text of summary.openQuestions) {
      questions.push({ text, owner: null, due: null, source });
    }
  }
  return { decisions, actions, questions };
}
