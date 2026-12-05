import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  buildAskContext,
  enrichSearchQuery,
} from "../src/lib/chat/context-builder.js";
import { chatProfile } from "../src/lib/chat/profile.js";
import { getDb } from "../src/lib/db.js";
import { ftsUpsertChunks } from "../src/lib/search/fts.js";
import { insertSegment, resetMeetingTables } from "./helpers/meetings-db.js";

const db = () => getDb();

const smallProfile = chatProfile({
  modelId: "gemma-4-e2b-qat-4bit",
  isLocal: true,
  contextWindow: 32_768,
});

function seedMeeting(args: {
  id: string;
  title: string;
  folderId?: string | null;
  startedAt?: number;
  summaryOverview?: string;
  segments?: { startMs: number; text: string; speaker?: string }[];
}) {
  const startedAt = args.startedAt ?? Date.UTC(2026, 2, 10, 14, 0);
  db()
    .prepare(
      `INSERT INTO meetings (id, title, status, started_at, created_at, folder_id)
       VALUES (?, ?, 'summarized', ?, ?, ?)`,
    )
    .run(args.id, args.title, startedAt, startedAt, args.folderId ?? null);

  if (args.summaryOverview) {
    db()
      .prepare(
        `INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, llm_model, created_at)
         VALUES (?, ?, ?, 'test', ?)`,
      )
      .run(
        args.id,
        JSON.stringify({
          overview: args.summaryOverview,
          keyPoints: [args.summaryOverview],
          decisions: [],
          actionItems: [
            { task: "Ship v2 docs", owner: "Alice", due: "Friday" },
          ],
          openQuestions: [],
        }),
        args.summaryOverview,
        startedAt,
      );
  }

  for (const [idx, seg] of (args.segments ?? []).entries()) {
    insertSegment({
      id: `${args.id}-seg-${idx}`,
      meetingId: args.id,
      idx,
      startMs: seg.startMs,
      endMs: seg.startMs + 8_000,
      text: seg.text,
      speakerLabel: seg.speaker ?? "Them 1",
    });
  }
}

beforeEach(() => {
  resetMeetingTables();
});

describe("enrichSearchQuery", () => {
  it("enriches short or referential follow-ups with prior user keywords", () => {
    const out = enrichSearchQuery("Why did she decide that?", [
      {
        id: 1,
        thread_id: "t1",
        role: "user",
        content: "Tell me about Alice moving the Apollo billing launch",
        blocks: [],
        cites: [],
        trace: null,
        model_id: null,
        provider: null,
        ms: null,
        created_at: 1,
      },
    ]);
    expect(out).toContain("Why did she decide that?");
    expect(out).toContain("Apollo");
    expect(out).toContain("billing");
  });
});

describe("buildAskContext", () => {
  it("loads the whole transcript into staticContext for single meetings under budget", async () => {
    seedMeeting({
      id: "m1",
      title: "Product Sync",
      summaryOverview: "Aligned on Q2 launch.",
      segments: [
        { startMs: 0, text: "Let's finalize the checkout flow this week." },
        { startMs: 60_000, text: "Agreed, beta goes live Friday." },
      ],
    });

    const ctx = await buildAskContext({
      db: db(),
      scope: { kind: "meeting", id: "m1" },
      question: "When is beta live?",
      history: [],
      profile: smallProfile,
      signal: new AbortController().signal,
    });

    expect(ctx.staticContext).toContain("Aligned on Q2 launch.");
    expect(ctx.staticContext).toContain("FULL TRANSCRIPT:");
    expect(ctx.staticContext).toContain("checkout flow");
    expect(ctx.dynamicContext).toBe("");
    expect(ctx.sources.allCites().length).toBeGreaterThanOrEqual(2);
    expect(ctx.steps.some((s) => s.name === "load_full_meeting")).toBe(true);
  });

  it("retrieves dynamic passages via FTS fallback when a single meeting exceeds budget", async () => {
    const longSegments = Array.from({ length: 120 }, (_, i) => ({
      startMs: i * 10_000,
      text:
        i === 75
          ? "Special secret keyword: flamingo protocol approved by Diana."
          : `General architecture discussion filler sentence number ${i} with enough words to exceed a small token budget comfortably.`,
    }));
    seedMeeting({
      id: "m-long",
      title: "Long Architecture Review",
      summaryOverview: "Long architecture session.",
      segments: longSegments,
    });
    const info = db()
      .prepare(
        `INSERT INTO meeting_chunks
           (meeting_id, ordinal, segment_ids, char_start, char_end, start_ms, end_ms, token_estimate, text_hash, model_id, created_at, kind)
         VALUES ('m-long', 75, '["m-long-seg-75"]', 0, 58, 750000, 758000, 15, 'h75', 'test', 1000, 'transcript')`,
      )
      .run();
    ftsUpsertChunks(db(), [
      {
        id: Number(info.lastInsertRowid),
        text: "Special secret keyword: flamingo protocol approved by Diana.",
        title: "Long Architecture Review",
      },
    ]);

    const tightProfile = { ...smallProfile, staticTranscriptBudget: 300 };
    const ctx = await buildAskContext({
      db: db(),
      scope: { kind: "meeting", id: "m-long" },
      question: "What happened with flamingo protocol?",
      history: [],
      profile: tightProfile,
      signal: new AbortController().signal,
      deps: {
        retrieve: vi.fn().mockResolvedValue({ status: "unavailable" }),
        hitText: () => "",
      },
    });

    expect(ctx.staticContext).toContain("Long architecture session.");
    expect(ctx.staticContext).not.toContain("FULL TRANSCRIPT:");
    expect(ctx.dynamicContext).toContain("flamingo protocol");
    expect(ctx.steps.some((s) => s.name === "search_meeting")).toBe(true);
  });

  it("includes child folders, summaries, items, and recent transcripts in folder scope", async () => {
    db()
      .prepare(
        "INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES ('f-root','Engineering','Platform team',NULL,1,1)",
      )
      .run();
    db()
      .prepare(
        "INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES ('f-sub','Payments',NULL,'f-root',1,1)",
      )
      .run();
    seedMeeting({
      id: "m1",
      title: "Infra Weekly",
      folderId: "f-root",
      startedAt: Date.UTC(2026, 2, 1),
      summaryOverview: "Cluster upgrade planned.",
      segments: [{ startMs: 0, text: "Cluster upgrade scheduled for Monday." }],
    });
    seedMeeting({
      id: "m2",
      title: "Billing Sync",
      folderId: "f-sub",
      startedAt: Date.UTC(2026, 2, 5),
      summaryOverview: "Stripe webhook retry fix discussed.",
      segments: [{ startMs: 0, text: "We added idempotency keys." }],
    });

    const ctx = await buildAskContext({
      db: db(),
      scope: { kind: "folder", id: "f-root" },
      question: "What is happening with billing?",
      history: [],
      profile: smallProfile,
      signal: new AbortController().signal,
      deps: {
        retrieve: vi.fn().mockResolvedValue({ status: "unavailable" }),
        hitText: () => "",
      },
    });

    expect(ctx.scopeHeading).toContain('Folder "Engineering"');
    expect(ctx.staticContext).toContain("Infra Weekly");
    expect(ctx.staticContext).toContain("Billing Sync");
    expect(ctx.staticContext).toContain("Cluster upgrade planned.");
    expect(ctx.staticContext).toContain("Stripe webhook retry fix discussed.");
    expect(ctx.dynamicContext).toContain("Ship v2 docs");
    expect(ctx.dynamicContext).toContain("Ship v2 docs");
  });

  it("handles scope all with folder/meeting index and open items", async () => {
    seedMeeting({
      id: "m1",
      title: "Design Critique",
      summaryOverview: "Navigation drawer simplified.",
    });

    const ctx = await buildAskContext({
      db: db(),
      scope: { kind: "all", id: null },
      question: "Any updates on navigation drawer?",
      history: [],
      profile: smallProfile,
      signal: new AbortController().signal,
      deps: {
        retrieve: vi.fn().mockResolvedValue({ status: "unavailable" }),
        hitText: () => "",
      },
    });

    expect(ctx.scopeHeading).toContain("All meetings");
    expect(ctx.staticContext).toContain("Design Critique");
    expect(ctx.dynamicContext).toContain("Ship v2 docs");
  });
});
