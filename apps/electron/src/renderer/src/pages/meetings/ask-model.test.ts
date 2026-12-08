import type {
  ChatCite,
  ChatMessage,
  ChatThread,
  ChatTrace,
} from "@openstyle/validations";
import { describe, expect, it } from "vitest";
import {
  answerBlocks,
  askErrorView,
  checkQuestion,
  citeKindKey,
  citesForLabels,
  citeTarget,
  citeView,
  clarifyAnywayTurn,
  clarifyEnabled,
  clarifyPickTurn,
  danglingQuestion,
  filterThreads,
  formatLatency,
  formatTimestamp,
  lastUserPrompt,
  mergeMessages,
  notFoundLeads,
  progressKey,
  readSelectedThread,
  rememberSelectedThread,
  researchTrail,
  sameScope,
  scopeKey,
  scopeOfThread,
  shortModelName,
  showAllTurn,
  stripCiteMarkersForCopy,
  summarizeTrace,
  threadTitle,
  unsavedQuestion,
  widenedScope,
  widerOffer,
} from "./ask-model";

function cite(over: Partial<ChatCite> = {}): ChatCite {
  return {
    label: "S1",
    kind: "transcript",
    meeting_id: "m1",
    title: "Weekly sync",
    started_at: null,
    start_ms: 760_000,
    item_id: null,
    text: "We ship on Friday.",
    ...over,
  };
}

function trace(steps: ChatTrace["steps"]): ChatTrace {
  return {
    intent: null,
    router: "default",
    steps,
    calls: steps.length,
    sources_dropped: [],
    history_turns_dropped: 0,
    source_tokens: 0,
  };
}

const tool = (name: string, rows: number | null) => ({
  stage: "tool" as const,
  name,
  rows,
  ms: 5,
  note: null,
});

describe("formatTimestamp", () => {
  it("writes mm:ss", () => {
    expect(formatTimestamp(0)).toBe("00:00");
    expect(formatTimestamp(760_000)).toBe("12:40");
    expect(formatTimestamp(65_999)).toBe("01:05");
  });
  it("lets the minutes pass 59", () => {
    expect(formatTimestamp(4_503_000)).toBe("75:03");
  });
  it("guards a bad value", () => {
    expect(formatTimestamp(-5)).toBe("00:00");
    expect(formatTimestamp(Number.NaN)).toBe("00:00");
  });
});

describe("summarizeTrace", () => {
  it("returns nothing for no trace", () => {
    expect(summarizeTrace(null)).toEqual([]);
    expect(summarizeTrace(trace([]))).toEqual([]);
  });
  it("counts rows of search and calls of read tools", () => {
    const parts = summarizeTrace(
      trace([
        { stage: "route", name: "default", rows: null, ms: 1, note: null },
        tool("search_chunks", 3),
        tool("search_chunks", 1),
        tool("get_meeting_summary", 1),
      ]),
    );
    expect(parts).toEqual([
      { key: "searched", count: 4 },
      { key: "readSummary", count: 1 },
    ]);
  });
  it("keeps a search that found 0 rows", () => {
    expect(summarizeTrace(trace([tool("search_chunks", 0)]))).toEqual([
      { key: "searched", count: 0 },
    ]);
  });
  it("sums the list tools and ignores unknown tools", () => {
    const parts = summarizeTrace(
      trace([
        tool("list_action_items", 5),
        tool("list_decisions_questions", 2),
        tool("get_transcript_window", 3),
        tool("folder_status", 1),
      ]),
    );
    expect(parts).toEqual([
      { key: "readTranscript", count: 1 },
      { key: "listed", count: 7 },
    ]);
  });
});

describe("citeView", () => {
  it("gives the time and the title", () => {
    expect(citeView(cite())).toEqual({
      label: "S1",
      time: "12:40",
      title: "Weekly sync",
    });
  });
  it("gives no time for a summary cite and no title for a blank title", () => {
    expect(citeView(cite({ start_ms: null, title: "  " }))).toEqual({
      label: "S1",
      time: null,
      title: null,
    });
  });
});

describe("citeTarget", () => {
  it("opens the transcript at start_ms for this meeting", () => {
    expect(citeTarget(cite(), "m1", null)).toEqual({
      kind: "transcript",
      startMs: 760_000,
    });
    expect(citeTarget(cite({ kind: "window" }), "m1", null)).toEqual({
      kind: "transcript",
      startMs: 760_000,
    });
  });
  it("opens the summary for a summary or item cite", () => {
    expect(
      citeTarget(cite({ kind: "summary", start_ms: null }), "m1", null),
    ).toEqual({ kind: "summary" });
    expect(
      citeTarget(cite({ kind: "item", start_ms: null }), "m1", null),
    ).toEqual({ kind: "summary" });
  });
  it("opens another meeting when it exists or when the list is unknown", () => {
    const other = cite({ meeting_id: "m2" });
    expect(citeTarget(other, "m1", null)).toEqual({
      kind: "meeting",
      meetingId: "m2",
      startMs: 760_000,
    });
    expect(citeTarget(other, "m1", new Set(["m1", "m2"])).kind).toBe("meeting");
  });
  it("marks a meeting that is not in the known list as removed", () => {
    expect(
      citeTarget(cite({ meeting_id: "gone" }), "m1", new Set(["m1"])),
    ).toEqual({ kind: "removed" });
  });
});

describe("citesForLabels", () => {
  it("keeps the label order, skips unknown labels and duplicates", () => {
    const cites = [cite({ label: "S1" }), cite({ label: "S2" })];
    expect(
      citesForLabels(["S2", "S9", "S1", "S2"], cites).map((c) => c.label),
    ).toEqual(["S2", "S1"]);
    expect(citesForLabels([], cites)).toEqual([]);
  });
});

describe("answerBlocks", () => {
  const base: ChatMessage = {
    id: 1,
    thread_id: "t",
    role: "assistant",
    content: "",
    blocks: [],
    cites: [],
    trace: null,
    model_id: null,
    provider: null,
    ms: null,
    created_at: 0,
  };
  it("returns the blocks", () => {
    const blocks = [{ kind: "read_only" as const }];
    expect(answerBlocks({ ...base, blocks })).toBe(blocks);
  });
  it("turns plain content into one markdown block", () => {
    expect(answerBlocks({ ...base, content: "Hello" })).toEqual([
      { kind: "markdown", text: "Hello", cites: [] },
    ]);
  });
  it("returns nothing for an empty answer", () => {
    expect(answerBlocks({ ...base, content: "  " })).toEqual([]);
  });
});

describe("threadTitle", () => {
  const thread = (title: string | null): ChatThread => ({
    id: "t",
    meeting_id: "m1",
    folder_id: null,
    title,
    created_at: 0,
    updated_at: 0,
  });
  it("uses the first question on one line", () => {
    expect(threadTitle(thread("What did\n we  decide?"))).toBe(
      "What did we decide?",
    );
  });
  it("cuts a long title at 60 characters", () => {
    const out = threadTitle(thread("x".repeat(200)));
    expect(out?.length).toBe(60);
    expect(out?.endsWith("…")).toBe(true);
  });
  it("gives null for no title", () => {
    expect(threadTitle(thread(null))).toBeNull();
    expect(threadTitle(thread("   "))).toBeNull();
  });
});

describe("checkQuestion", () => {
  it("trims and accepts", () => {
    expect(checkQuestion("  hi  ")).toEqual({
      text: "hi",
      ok: true,
      tooLong: false,
    });
  });
  it("refuses empty text", () => {
    expect(checkQuestion("   ").ok).toBe(false);
  });
  it("accepts 1000 characters and refuses 1001", () => {
    expect(checkQuestion("a".repeat(1000)).ok).toBe(true);
    const over = checkQuestion("a".repeat(1001));
    expect(over.ok).toBe(false);
    expect(over.tooLong).toBe(true);
  });
});

describe("askErrorView", () => {
  it("maps the 409 reasons", () => {
    expect(askErrorView(409, "off")).toEqual({
      key: "errOff",
      action: "settings",
    });
    expect(askErrorView(409, "no_model")).toEqual({
      key: "errNoModel",
      action: "models",
    });
    expect(askErrorView(409, "provider_not_ready")).toEqual({
      key: "errProviderNotReady",
      action: "models",
    });
    expect(askErrorView(409, "model_missing")).toEqual({
      key: "errModelMissing",
      action: "models",
    });
    expect(askErrorView(409, "busy")).toEqual({
      key: "errBusy",
      action: "retry",
    });
    expect(askErrorView(409, "scope_missing")).toEqual({
      key: "errScope",
      action: "none",
    });
  });
  it("maps 502, an unknown reason and a network error to Retry", () => {
    const failed = { key: "errFailed", action: "retry" };
    expect(askErrorView(502, "failed")).toEqual(failed);
    expect(askErrorView(409, "other")).toEqual(failed);
    expect(askErrorView(500, null)).toEqual(failed);
    expect(askErrorView(null, null)).toEqual(failed);
  });
});

describe("thread that outlives the tab (P1.2)", () => {
  const msg = (id: number, role: "user" | "assistant", content: string) =>
    ({
      id,
      thread_id: "t1",
      role,
      content,
      blocks: [],
      cites: [],
      trace: null,
      model_id: null,
      provider: null,
      ms: null,
      created_at: id,
    }) as ChatMessage;

  it("merges messages once, in the order of the ids", () => {
    const u = msg(1, "user", "q");
    const a = msg(2, "assistant", "a");
    expect(mergeMessages([u], [u, a]).map((m) => m.id)).toEqual([1, 2]);
    expect(mergeMessages([a, u], []).map((m) => m.id)).toEqual([1, 2]);
  });

  it("draws the pending question only when the thread does not hold it", () => {
    const u = msg(1, "user", "Why?");
    expect(unsavedQuestion([u], "Why?")).toBeNull();
    expect(unsavedQuestion([u], " Why? ")).toBeNull();
    expect(unsavedQuestion([], "Why?")).toBe("Why?");
    expect(unsavedQuestion([u, msg(2, "assistant", "a")], "Why?")).toBe("Why?");
    expect(unsavedQuestion([u], null)).toBeNull();
  });

  it("finds a question that has no answer and no running turn", () => {
    const u = msg(1, "user", "Why?");
    expect(danglingQuestion([u], false)).toBe("Why?");
    expect(danglingQuestion([u], true)).toBeNull();
    expect(danglingQuestion([u, msg(2, "assistant", "a")], false)).toBeNull();
    expect(danglingQuestion([], false)).toBeNull();
  });

  it("remembers the thread of each meeting", () => {
    expect(readSelectedThread("m-x")).toBeNull();
    rememberSelectedThread("m-x", "t9");
    expect(readSelectedThread("m-x")).toBe("t9");
    expect(readSelectedThread("m-y")).toBeNull();
  });
});

describe("scope (spec 11.6)", () => {
  const thread = (over: Partial<ChatThread> = {}): ChatThread => ({
    id: "t1",
    meeting_id: null,
    folder_id: null,
    title: null,
    created_at: 1,
    updated_at: 1,
    ...over,
  });
  const message = (over: Partial<ChatMessage> = {}): ChatMessage => ({
    id: 2,
    thread_id: "t1",
    role: "assistant",
    content: "",
    blocks: [],
    cites: [],
    trace: null,
    model_id: null,
    provider: null,
    ms: null,
    created_at: 1,
    ...over,
  });

  it("keys: one key for each scope", () => {
    expect(scopeKey({ kind: "all" })).toBe("all");
    expect(scopeKey({ kind: "meeting", id: "m1" })).toBe("meeting:m1");
    expect(scopeKey({ kind: "folder", id: "f1" })).toBe("folder:f1");
    expect(sameScope({ kind: "all" }, { kind: "all" })).toBe(true);
    expect(
      sameScope({ kind: "folder", id: "a" }, { kind: "meeting", id: "a" }),
    ).toBe(false);
  });

  it("a thread with no meeting and no folder is scope A", () => {
    expect(scopeOfThread(thread())).toEqual({ kind: "all" });
    expect(scopeOfThread(thread({ meeting_id: "m1" }))).toEqual({
      kind: "meeting",
      id: "m1",
    });
    expect(scopeOfThread(thread({ folder_id: "f1" }))).toEqual({
      kind: "folder",
      id: "f1",
    });
  });

  it("widerOffer reads the not_found block of the message", () => {
    const wider = { kind: "folder" as const, id: "f1", name: "Atlas" };
    const block = {
      kind: "not_found" as const,
      scope: { kind: "meeting" as const, id: "m1" },
      reason: "no_sources" as const,
      nearest: [],
      wider,
    };
    expect(widerOffer(message({ blocks: [block] }))).toEqual(wider);
    expect(
      widerOffer(message({ blocks: [{ ...block, wider: null }] })),
    ).toBeNull();
    expect(widerOffer(message())).toBeNull();
  });

  it("widenedScope is set only when the answer came from another scope", () => {
    const base = { kind: "meeting" as const, id: "m1" };
    const t = (scope?: ChatTrace["scope"]) => ({
      ...trace([]),
      ...(scope ? { scope } : {}),
    });
    expect(widenedScope(message({ trace: t(base) }), base)).toBeNull();
    expect(widenedScope(message({ trace: t() }), base)).toBeNull();
    expect(widenedScope(message({ trace: null }), base)).toBeNull();
    expect(widenedScope(message({ trace: t({ kind: "all" }) }), base)).toEqual({
      kind: "all",
    });
  });

  it("with no own meeting (folder tab, Ask page) every cite opens its meeting at the time", () => {
    expect(citeTarget(cite(), null, null)).toEqual({
      kind: "meeting",
      meetingId: "m1",
      startMs: 760_000,
    });
    expect(citeTarget(cite(), null, new Set(["other"]))).toEqual({
      kind: "removed",
    });
  });

  it("errors: widen_not_offered has its own text", () => {
    expect(askErrorView(409, "widen_not_offered")).toEqual({
      key: "errWiden",
      action: "none",
    });
  });
});

describe("clarify turns (D20)", () => {
  it("a chip sends its ask as a plain question", () => {
    expect(
      clarifyPickTurn('When is the review? (in the folder "Harbor")'),
    ).toEqual({ question: 'When is the review? (in the folder "Harbor")' });
    expect("no_clarify" in clarifyPickTurn("x")).toBe(false);
  });

  it("Answer anyway sends the question again with no_clarify", () => {
    expect(clarifyAnywayTurn("status?")).toEqual({
      question: "status?",
      no_clarify: true,
    });
  });

  it("Show all sends the question of a capped list again with show_all", () => {
    expect(showAllTurn("What are the open items?")).toEqual({
      question: "What are the open items?",
      show_all: true,
    });
  });

  it("the setting is on unless the row says false", () => {
    expect(clarifyEnabled(undefined)).toBe(true);
    expect(clarifyEnabled("true")).toBe(true);
    expect(clarifyEnabled("")).toBe(true);
    expect(clarifyEnabled("false")).toBe(false);
  });

  it("a clarify message with no text still gives its block", () => {
    const block = {
      kind: "clarify" as const,
      why: "intent" as const,
      subject: null,
      options: [
        { label: "Summary", key: "summary", ask: "Give me a summary." },
        { label: "Decisions", key: "decisions", ask: "What was decided?" },
      ],
    };
    const m = {
      id: "m1",
      role: "assistant",
      content: "",
      blocks: [block],
      cites: [],
    } as unknown as ChatMessage;
    expect(answerBlocks(m)).toEqual([block]);
  });
});

describe("research mode (D21)", () => {
  const research = {
    iterations: 3,
    max_iter: 4,
    meetings: 3,
    searches: 4,
    done: "max_iter" as const,
    open_leads: [
      "Confirm the delivery date with Vendor B",
      "Book the demo room for the launch",
      "A third lead that is open",
      "A fourth lead that is open",
    ],
  };
  const trace = (r?: typeof research): ChatTrace => ({
    intent: "lookup",
    router: "default",
    steps: [],
    calls: 3,
    sources_dropped: [],
    history_turns_dropped: 0,
    source_tokens: 0,
    ...(r ? { research: r } : {}),
  });

  it("gives the trail fields only for a research turn", () => {
    expect(researchTrail(null)).toBeNull();
    expect(researchTrail(trace())).toBeNull();
    expect(researchTrail(trace(research))).toEqual(research);
  });

  it("names at most 3 open leads, each cut short", () => {
    const text = notFoundLeads(research);
    expect(text.split("; ")).toHaveLength(3);
    expect(text).not.toContain("fourth");
    expect(
      notFoundLeads({ ...research, open_leads: ["x".repeat(100)] }).length,
    ).toBeLessThanOrEqual(60);
    expect(notFoundLeads({ ...research, open_leads: [] })).toBe("");
  });

  it("writes the step text of a research turn from fields, plural on the leads", () => {
    expect(
      progressKey({
        stage: "researching",
        count: null,
        iteration: 2,
        max_iter: 4,
        lead_index: 2,
        leads: 3,
      }),
    ).toEqual({
      key: "meetings.ask.step.researching",
      count: 3,
      vars: { round: 2, max: 4, lead: 2, leads: 3 },
    });
    expect(
      progressKey({
        stage: "researching",
        count: null,
        iteration: 1,
        max_iter: 4,
      })?.count,
    ).toBe(1);
    expect(progressKey({ stage: "answering", count: null })?.key).toBe(
      "meetings.ask.step.answering",
    );
    expect(progressKey({ stage: "searching", count: 5 })).toEqual({
      key: "meetings.ask.step.searching",
      count: 5,
      vars: {},
    });
    expect(progressKey({ stage: "thinking", count: null })).toEqual({
      key: "meetings.ask.step.thinking",
      count: 0,
      vars: {},
    });
    expect(
      progressKey({ stage: "tool", count: null, detail: "search" }),
    ).toEqual({
      key: "meetings.ask.step.tool",
      count: 0,
      vars: {},
    });
    expect(progressKey(null)).toBeNull();
  });
});

describe("stripCiteMarkersForCopy", () => {
  it("strips inline [S#] markers while preserving markdown links", () => {
    expect(
      stripCiteMarkersForCopy(
        "We launch on Friday [S1]. See [docs](https://example.com) [S2].",
      ),
    ).toBe("We launch on Friday. See [docs](https://example.com).");
  });
});

describe("Ask UI revamp helpers", () => {
  it("maps cite kinds to user-facing source kind keys", () => {
    expect(citeKindKey("summary")).toBe("summary");
    expect(citeKindKey("item")).toBe("item");
    expect(citeKindKey("transcript")).toBe("transcript");
    expect(citeKindKey("window")).toBe("transcript");
    expect(citeKindKey("live")).toBe("transcript");
  });

  it("formats latency cleanly", () => {
    expect(formatLatency(null)).toBeNull();
    expect(formatLatency(0)).toBeNull();
    expect(formatLatency(640)).toBe("640ms");
    expect(formatLatency(1420)).toBe("1.4s");
  });

  it("strips provider and server prefixes from model ids", () => {
    expect(shortModelName(null)).toBeNull();
    expect(shortModelName("local-mlx-llm/gemma-4-e2b-qat-4bit")).toBe(
      "gemma-4-e2b-qat-4bit",
    );
    expect(shortModelName("server::srv1::mlx-community/Qwen4-35B-A3B")).toBe(
      "Qwen4-35B-A3B",
    );
  });

  it("filters threads by title substring (case-insensitive)", () => {
    const list: ChatThread[] = [
      {
        id: "t1",
        meeting_id: null,
        folder_id: null,
        title: "Alpha 7 release plan",
        created_at: 1,
        updated_at: 1,
      },
      {
        id: "t2",
        meeting_id: null,
        folder_id: null,
        title: "Budget review",
        created_at: 2,
        updated_at: 2,
      },
    ];
    expect(filterThreads(list, "")).toHaveLength(2);
    expect(filterThreads(list, "ALPHA")).toEqual([list[0]]);
    expect(filterThreads(list, "none")).toEqual([]);
  });

  it("finds the last non-empty user prompt for Regenerate", () => {
    const msgs = [
      { id: 1, role: "user", content: "First question" },
      { id: 2, role: "assistant", content: "First answer" },
      { id: 3, role: "user", content: "Follow-up" },
      { id: 4, role: "assistant", content: "Follow-up answer" },
    ] as unknown as ChatMessage[];
    expect(lastUserPrompt(msgs)).toBe("Follow-up");
    expect(lastUserPrompt([])).toBeNull();
  });
});
