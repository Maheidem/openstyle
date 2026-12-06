import type { ChatCite } from "@openstyle/validations";
import type { SourceMap } from "./types.js";

/** Fold accents, lowercase, and strip punctuation into normalized space-separated tokens. */
export function normalizeForMatch(text: string): string {
  return text
    .normalize("NFD")
    .replace(/\p{M}+/gu, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s]/gu, " ")
    .replace(/\s+/g, " ")
    .trim();
}

const WORD_RE = /[\p{L}\p{N}]{2,}/gu;

function foldWords(text: string): string[] {
  return (
    text
      .normalize("NFD")
      .replace(/\p{M}+/gu, "")
      .toLowerCase()
      .match(WORD_RE) ?? []
  ).filter((w) => w.length > 2 || /\d/.test(w));
}

/**
 * Matches inline `[S1]`, `[S1, S3]`, `[S1; S2]` citation markers only.
 * Leaves markdown links `[label](url)`, checkboxes `- [ ]` / `- [x]`,
 * and generic numeric brackets `[1]` untouched.
 */
const INLINE_CITE_GROUP_RE =
  /[ \t]*\[(\s*S\d+(?:\s*(?:,|;|and|e|y|und)\s*S\d+)*\s*)\](?!\()/giu;

/** Extract a short clause around `offset` to match against transcript segments. */
function surroundingClause(text: string, offset: number): string {
  const start = Math.max(0, offset - 220);
  const slice = text.slice(start, offset);
  const breakIdx = Math.max(
    slice.lastIndexOf("\n"),
    slice.lastIndexOf(". "),
    slice.lastIndexOf("! "),
    slice.lastIndexOf("? "),
  );
  return breakIdx >= 0 ? slice.slice(breakIdx + 1) : slice;
}

/** Best-effort refinement of transcript source `startMs` toward the cited sentence. */
function refineSourceStartMs(
  label: string,
  clause: string,
  sources: SourceMap,
): void {
  const src = sources.get(label);
  const segs = sources.segments.get(label);
  if (
    !src ||
    !segs ||
    segs.length <= 1 ||
    (src.kind !== "transcript" && src.kind !== "window")
  ) {
    return;
  }
  const words = new Set(foldWords(clause));
  if (words.size === 0) return;
  let best = segs[0];
  let bestHits = 0;
  for (const seg of segs) {
    let hits = 0;
    for (const w of foldWords(seg.text)) {
      if (words.has(w)) hits++;
    }
    if (hits > bestHits) {
      bestHits = hits;
      best = seg;
    }
  }
  if (best && bestHits > 0) {
    src.startMs = best.startMs;
  }
}

export interface SanitizedCitations {
  markdown: string;
  cites: ChatCite[];
  labels: string[];
}

/**
 * Non-destructive inline citation sanitizer:
 * - Expands `[S1, S3]` into `[S1][S3]` for uniform chip rendering
 * - Drops only invented labels (not present in `sources`) without deleting prose
 * - Refines transcript timestamp best-effort from the citing clause
 * - Returns cited `ChatCite[]` in order of first mention
 */
export function extractAndSanitizeCitations(
  rawMarkdown: string,
  sources: SourceMap,
): SanitizedCitations {
  const orderedLabels: string[] = [];
  const seen = new Set<string>();
  const refined = new Set<string>();

  const cleaned = rawMarkdown
    .replace(
      INLINE_CITE_GROUP_RE,
      (fullMatch, inner: string, offset: number) => {
        const tokens = inner.match(/S\d+/gi) ?? [];
        const valid: string[] = [];
        for (const raw of tokens) {
          const label = raw.toUpperCase();
          if (!sources.get(label)) continue;
          valid.push(label);
          if (!seen.has(label)) {
            seen.add(label);
            orderedLabels.push(label);
          }
          if (!refined.has(label)) {
            refined.add(label);
            refineSourceStartMs(
              label,
              surroundingClause(rawMarkdown, offset),
              sources,
            );
          }
        }
        if (valid.length === 0) return "";
        const prefix =
          fullMatch.startsWith(" ") || fullMatch.startsWith("\t") ? " " : "";
        return `${prefix}${valid.map((l) => `[${l}]`).join("")}`;
      },
    )
    .replace(/[ \t]+([.,;:!?])/g, "$1")
    .replace(/[ \t]{2,}/g, " ")
    .trim();

  const cites: ChatCite[] = [];
  for (const label of orderedLabels) {
    const cite = sources.toCite(label);
    if (cite) cites.push(cite);
  }

  return {
    markdown: cleaned,
    cites,
    labels: orderedLabels,
  };
}
