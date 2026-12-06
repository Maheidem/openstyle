import type { ChatMessage, ChatStreamEvent } from "@openstyle/validations";
import { SETTINGS_KEYS } from "@openstyle/validations";
import type { LanguageModel, ModelMessage } from "ai";
import { MockLanguageModelV4 } from "ai/test";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { buildAskContext } from "../src/lib/chat/context-builder.js";
import {
  buildHistoryMessages,
  resetMlxStreamFallbackForTest,
  runAskTurn,
} from "../src/lib/chat/engine.js";
import { chatProfile } from "../src/lib/chat/profile.js";
import { deleteSetting, getDb, writeSetting } from "../src/lib/db.js";
import { __resetLlmLanesForTests } from "../src/lib/llm/lane.js";
import { MLX_LLM_PROVIDER_ID } from "../src/lib/mlx-llm/constants.js";
import { insertSegment, resetMeetingTables } from "./helpers/meetings-db.js";

const db = () => getDb();

function seedThreadAndMeeting() {
  db()
    .prepare(
      `INSERT INTO meetings (id, title, status, started_at, created_at)
       VALUES ('m1', 'Product Review', 'summarized', 1000, 1000)`,
    )
    .run();
  db()
    .prepare(
      `INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, llm_model, created_at)
       VALUES ('m1', ?, 'Overview', 'test', 1000)`,
    )
    .run(
      JSON.stringify({
        overview: "Beta ships on Friday.",
        keyPoints: ["Beta ships on Friday."],
        decisions: ["Ship beta on Friday"],
        actionItems: [],
        openQuestions: [],
      }),
    );
  insertSegment({
    id: "seg-1",
    meetingId: "m1",
    idx: 0,
    startMs: 5_000,
    endMs: 12_000,
    text: "Alice confirmed beta ships on Friday.",
  });
  db()
    .prepare(
      `INSERT INTO chat_threads (id, meeting_id, folder_id, title, created_at, updated_at)
       VALUES ('t1', 'm1', NULL, NULL, 1000, 1000)`,
    )
    .run();
}

beforeEach(() => {
  db().exec("DELETE FROM chat_threads");
  db().exec("DELETE FROM llm_runs WHERE scope = 'chat'");
  resetMeetingTables();
  __resetLlmLanesForTests();
  resetMlxStreamFallbackForTest();
  seedThreadAndMeeting();
});

describe("chatProfile", () => {
  it("picks direct mode for small local E2B/E4B and agentic mode for 26B+ and cloud", () => {
    expect(
      chatProfile({
        modelId: "gemma-4-e2b-qat-4bit",
        isLocal: true,
        contextWindow: 32_768,
      }).mode,
    ).toBe("direct");
    expect(
      chatProfile({
        modelId: "gemma-4-e4b-qat-4bit",
        isLocal: true,
        contextWindow: 32_768,
      }).mode,
    ).toBe("direct");
    expect(
      chatProfile({
        modelId: "gemma-4-26b-a4b-4bit",
        isLocal: true,
        contextWindow: 32_768,
      }).mode,
    ).toBe("agentic");
    expect(
      chatProfile({
        modelId: "claude-sonnet-4-5",
        isLocal: false,
        contextWindow: 200_000,
      }).mode,
    ).toBe("agentic");
  });
});

describe("buildHistoryMessages", () => {
  it("drops oldest pairs when history exceeds token budget", () => {
    const tight = chatProfile({
      modelId: "gemma-4-e2b",
      isLocal: true,
      contextWindow: 4_096,
    });
    const history: ChatMessage[] = Array.from({ length: 12 }, (_, i) => ({
      id: i + 1,
      thread_id: "t1",
      role: i % 2 === 0 ? ("user" as const) : ("assistant" as const),
      content: `Turn ${i + 1} `.repeat(80),
      blocks: [],
      cites: [],
      trace: null,
      model_id: null,
      provider: null,
      ms: null,
      created_at: i + 1,
    }));
    const { messages, droppedTurns } = buildHistoryMessages(history, tight);
    expect(droppedTurns).toBeGreaterThan(0);
    expect(messages.length).toBeLessThan(history.length);
  });
});

describe("runAskTurn", () => {
  const fakeResolve = (provider: string, modelId: string) => async () => ({
    taskId: "meetingChat" as const,
    provider,
    modelId,
    temperature: 0.35,
    maxOutputTokens: 2048,
    timeoutMs: 30_000,
    reasoningEnabled: false,
    samplingParams: {},
    droppedKeys: [],
    presetKeys: { topLevel: [], chatTemplateKwargs: [] },
    source: { mode: "auto" as const },
  });

  const dummyModel = new MockLanguageModelV4({
    provider: "fake",
    modelId: "gemma-4-e2b-qat-4bit",
    doGenerate: async () => ({
      content: [{ type: "text", text: "ok" }],
      finishReason: { unified: "stop", raw: "stop" },
      usage: {
        inputTokens: { total: 10, noCache: 10, cacheRead: 0, cacheWrite: 0 },
        outputTokens: { total: 2, text: 2, reasoning: 0 },
      },
      warnings: [],
      response: { modelId: "gemma-4-e2b-qat-4bit" },
    }),
  });

  it("uses direct 1-call mode with no tools for small local models and sanitizes citations", async () => {
    const capturedOpts: {
      tools?: unknown;
      messages?: ModelMessage[];
      system?: string;
    }[] = [];

    const streamSpy = ((opts: Record<string, unknown>) => {
      capturedOpts.push({
        tools: opts.tools,
        messages: opts.messages as ModelMessage[],
        system: opts.system as string,
      });
      async function* parts() {
        yield {
          type: "text-delta",
          id: "1",
          text: "Beta ships on Friday [S1, S99].",
        };
        yield {
          type: "finish",
          finishReason: "stop",
          totalUsage: {
            inputTokens: 120,
            outputTokens: 12,
            inputTokenDetails: { cacheReadTokens: 80 },
          },
        };
      }
      return { fullStream: parts() } as never;
    }) as never;

    const events: ChatStreamEvent[] = [];
    const result = await runAskTurn({
      db: db(),
      threadId: "t1",
      scope: { kind: "meeting", id: "m1" },
      question: "When does beta ship?",
      history: [
        {
          id: 1,
          thread_id: "t1",
          role: "user",
          content: "Previous question",
          blocks: [],
          cites: [],
          trace: null,
          model_id: null,
          provider: null,
          ms: null,
          created_at: 1,
        },
        {
          id: 2,
          thread_id: "t1",
          role: "assistant",
          content: "Previous reply",
          blocks: [],
          cites: [],
          trace: null,
          model_id: null,
          provider: null,
          ms: null,
          created_at: 2,
        },
      ],
      signal: new AbortController().signal,
      onEvent: (ev) => events.push(ev),
      deps: {
        resolveTaskCall: fakeResolve(
          MLX_LLM_PROVIDER_ID,
          "mlx-llm/gemma-4-e2b-qat-4bit",
        ),
        createModel: async () => dummyModel as LanguageModel,
        streamText: streamSpy,
      },
    });

    expect(capturedOpts[0]?.tools).toBeUndefined();
    expect(capturedOpts[0]?.messages?.slice(0, 2)).toEqual([
      { role: "user", content: "Previous question" },
      { role: "assistant", content: "Previous reply" },
    ]);
    expect(result.content).toBe("Beta ships on Friday [S1].");
    expect(result.blocks[0]).toEqual({
      kind: "markdown",
      text: "Beta ships on Friday [S1].",
      cites: ["S1"],
    });
    expect(result.cites.map((c) => c.label)).toEqual(["S1"]);
    expect(events.some((e) => e.type === "delta")).toBe(true);
  });

  it("passes the 4 tools in agentic mode for cloud models", async () => {
    let seenTools: Record<string, unknown> | undefined;
    const streamSpy = ((opts: Record<string, unknown>) => {
      seenTools = opts.tools as Record<string, unknown>;
      async function* parts() {
        yield { type: "tool-call", toolName: "search" };
        yield { type: "text-delta", id: "1", text: "Done [S1]." };
        yield { type: "finish", finishReason: "stop", totalUsage: {} };
      }
      return { fullStream: parts() } as never;
    }) as never;

    const events: ChatStreamEvent[] = [];
    await runAskTurn({
      db: db(),
      threadId: "t1",
      scope: { kind: "meeting", id: "m1" },
      question: "Search everything",
      history: [],
      signal: new AbortController().signal,
      onEvent: (ev) => events.push(ev),
      deps: {
        resolveTaskCall: fakeResolve("anthropic", "claude-sonnet-4-5"),
        createModel: async () => dummyModel as LanguageModel,
        streamText: streamSpy,
      },
    });

    expect(Object.keys(seenTools ?? {}).sort()).toEqual([
      "list_items",
      "list_meetings",
      "read_meeting",
      "search",
    ]);
    expect(
      events.some(
        (e) =>
          e.type === "status" && e.stage === "tool" && e.detail === "search",
      ),
    ).toBe(true);
  });

  it("falls back automatically to non-streaming when MLX rejects stream: true", async () => {
    const streamMock = vi.fn().mockImplementation(() => {
      async function* failing() {
        yield {
          type: "error",
          error: new Error("stream is not supported"),
        };
      }
      return { fullStream: failing() };
    });
    const genMock = vi.fn().mockResolvedValue({
      text: "Fallback reply [S1].",
      finishReason: "stop",
      usage: { inputTokens: 20, outputTokens: 5 },
    });

    const res1 = await runAskTurn({
      db: db(),
      threadId: "t1",
      scope: { kind: "meeting", id: "m1" },
      question: "Q1",
      history: [],
      signal: new AbortController().signal,
      deps: {
        resolveTaskCall: fakeResolve(
          MLX_LLM_PROVIDER_ID,
          "mlx-llm/gemma-4-e2b-qat-4bit",
        ),
        createModel: async () => dummyModel as LanguageModel,
        streamText: streamMock as never,
        generateText: genMock as never,
      },
    });
    expect(res1.content).toBe("Fallback reply [S1].");
    expect(streamMock).toHaveBeenCalledTimes(1);
    expect(genMock).toHaveBeenCalledTimes(1);

    // Second turn goes straight to generateText once latched.
    await runAskTurn({
      db: db(),
      threadId: "t1",
      scope: { kind: "meeting", id: "m1" },
      question: "Q2",
      history: [],
      signal: new AbortController().signal,
      deps: {
        resolveTaskCall: fakeResolve(
          MLX_LLM_PROVIDER_ID,
          "mlx-llm/gemma-4-e2b-qat-4bit",
        ),
        createModel: async () => dummyModel as LanguageModel,
        streamText: streamMock as never,
        generateText: genMock as never,
      },
    });
    expect(streamMock).toHaveBeenCalledTimes(1);
    expect(genMock).toHaveBeenCalledTimes(2);
  });

  it("preserves partial streamed text when stopped by user signal", async () => {
    const controller = new AbortController();
    const streamSpy = (() => {
      async function* partial() {
        yield { type: "text-delta", id: "1", text: "Partial streamed text " };
        controller.abort(new DOMException("Stopped by user", "AbortError"));
        throw new DOMException("Aborted", "AbortError");
      }
      return { fullStream: partial() };
    }) as never;

    const res = await runAskTurn({
      db: db(),
      threadId: "t1",
      scope: { kind: "meeting", id: "m1" },
      question: "Keep talking",
      history: [],
      signal: controller.signal,
      deps: {
        resolveTaskCall: fakeResolve(
          MLX_LLM_PROVIDER_ID,
          "mlx-llm/gemma-4-e2b-qat-4bit",
        ),
        createModel: async () => dummyModel as LanguageModel,
        streamText: streamSpy,
      },
    });

    expect(res.content).toBe("Partial streamed text");
    expect(res.trace.steps.at(-1)?.note).toBe("stopped");
  });

  it("includes owner_name, calendar attendees, and skips duplicate summary retrieval in long meetings", async () => {
    writeSetting(SETTINGS_KEYS.ownerName, "Marcos");
    db()
      .prepare("UPDATE meetings SET calendar_attendees = ? WHERE id = 'm1'")
      .run(JSON.stringify([{ name: "Luca", email: "luca@example.com" }]));
    // Force retrieval path (beyond tiny direct transcript budget).
    for (let i = 1; i <= 12; i++) {
      insertSegment({
        id: `seg-long-${i}`,
        meetingId: "m1",
        idx: i,
        startMs: i * 30_000,
        endMs: i * 30_000 + 20_000,
        speakerLabel: i % 2 === 0 ? "2" : "1",
        text: `Segment ${i} `.repeat(30),
      });
    }

    const tightProfile = {
      ...chatProfile({
        modelId: "gemma-4-e2b-qat-4bit",
        isLocal: true,
        contextWindow: 8192,
      }),
      staticTranscriptBudget: 100,
    };

    const ctx = await buildAskContext({
      db: db(),
      scope: { kind: "meeting", id: "m1" },
      question: "Quem são os speakers?",
      history: [],
      profile: tightProfile,
      signal: new AbortController().signal,
      deps: {
        retrieve: async () => ({
          status: "ok" as const,
          modelId: "embed-test",
          rerank: "off" as const,
          hits: [
            {
              chunkId: 1,
              meetingId: "m1",
              score: 0.99,
              ordinal: 0,
              kind: "summary" as const,
              startMs: null,
              endMs: null,
            },
          ],
        }),
        hitText: () => "Duplicate summary hit",
      },
    });

    expect(ctx.staticContext).toContain('Recording owner ("Me"): Marcos');
    expect(ctx.staticContext).toContain("Calendar attendees: Luca");
    expect(ctx.staticContext).toContain("Participants: Them 1, Them 2");
    const summaryCites = ctx.sources
      .allCites()
      .filter((c) => c.kind === "summary");
    expect(summaryCites).toHaveLength(1);

    deleteSetting(SETTINGS_KEYS.ownerName);
  });
});
