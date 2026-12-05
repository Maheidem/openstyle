import { describe, expect, it } from "vitest";
import {
  extractAndSanitizeCitations,
  normalizeForMatch,
} from "../src/lib/chat/citations.js";
import { SourceMap } from "../src/lib/chat/types.js";

function makeSources() {
  const sources = new SourceMap();
  const s1 = sources.add({
    kind: "transcript",
    meetingId: "m1",
    title: "Weekly Sync",
    startedAt: 10_000,
    startMs: 5_000,
    endMs: 65_000,
    itemId: null,
    text: "Alice: We decided to ship on Friday.\nBob: Let's freeze features on Wednesday.",
  });
  sources.segments.set(s1.label, [
    { startMs: 5_000, text: "Alice: We decided to ship on Friday." },
    {
      startMs: 42_000,
      text: "Bob: Let's freeze features on Wednesday.",
    },
  ]);
  sources.add({
    kind: "summary",
    meetingId: "m1",
    title: "Weekly Sync",
    startedAt: 10_000,
    startMs: null,
    endMs: null,
    itemId: null,
    text: "Summary overview of Weekly Sync.",
  });
  return sources;
}

describe("normalizeForMatch", () => {
  it("folds accents, lowercases, and strips punctuation", () => {
    expect(normalizeForMatch("Decisão: Ação & Revisão!")).toBe(
      "decisao acao revisao",
    );
  });
});

describe("extractAndSanitizeCitations", () => {
  it("keeps valid inline citations and expands comma/conjunction groups", () => {
    const sources = makeSources();
    const res = extractAndSanitizeCitations(
      "We will freeze features on Wednesday [S1, S2].",
      sources,
    );
    expect(res.markdown).toBe("We will freeze features on Wednesday [S1][S2].");
    expect(res.labels).toEqual(["S1", "S2"]);
    expect(res.cites.map((c) => c.label)).toEqual(["S1", "S2"]);
  });

  it("drops invented citation labels without deleting prose", () => {
    const sources = makeSources();
    const res = extractAndSanitizeCitations(
      "Feature freeze is Wednesday [S99] and release is Friday [S1, S42].",
      sources,
    );
    expect(res.markdown).toBe(
      "Feature freeze is Wednesday and release is Friday [S1].",
    );
    expect(res.labels).toEqual(["S1"]);
  });

  it("preserves markdown links, task checkboxes, and numeric brackets", () => {
    const sources = makeSources();
    const md = [
      "- [ ] Send checklist [1] to [team docs](https://example.com) [S1]",
      "- [x] Done item",
    ].join("\n");
    const res = extractAndSanitizeCitations(md, sources);
    expect(res.markdown).toBe(md);
    expect(res.labels).toEqual(["S1"]);
  });

  it("refines transcript startMs toward the cited segment", () => {
    const sources = makeSources();
    const res = extractAndSanitizeCitations(
      "Bob proposed we freeze features on Wednesday [S1].",
      sources,
    );
    expect(res.cites[0]?.start_ms).toBe(42_000);
  });
});
