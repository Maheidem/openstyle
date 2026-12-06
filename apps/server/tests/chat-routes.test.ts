// The Ask routes (routes/chat.ts): threads, SSE streaming, reattach, Stop, and JSON fallback.
import {
  type ChatStreamEvent,
  chatAskReplySchema,
  chatGateErrorSchema,
  chatStreamEventSchema,
  chatThreadDetailSchema,
  chatThreadSchema,
  SETTINGS_KEYS,
} from "@openstyle/validations";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { jsonRequest } from "./helpers/http.js";
import { resetMeetingTables } from "./helpers/meetings-db.js";
import { seedTestModel } from "./helpers/workflow-harness.js";

const engine = vi.hoisted(() => ({
  runAskTurn: vi.fn(),
}));

vi.mock("../src/lib/chat/engine.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/lib/chat/engine.js")>()),
  runAskTurn: engine.runAskTurn,
}));

vi.mock("../src/lib/model-registry.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/lib/model-registry.js")>()),
  fetchModelsFromRegistry: vi.fn().mockResolvedValue({}),
}));

import createApp from "../src/index.js";
import type { AskTurnInput } from "../src/lib/chat/engine.js";
import { deleteSetting, getDb, writeSetting } from "../src/lib/db.js";
import { __resetLlmLanesForTests } from "../src/lib/llm/lane.js";
import { __clearModeCacheForTests } from "../src/lib/llm/model-profiles.js";

const app = createApp();
const db = () => getDb();

const SAMPLE_CITE = {
  label: "S1",
  kind: "summary" as const,
  meeting_id: "m1",
  title: "Launch review",
  started_at: 1000,
  start_ms: null,
  item_id: null,
  text: "The team picked the harbor theme.",
};

function turnResult(over: Record<string, unknown> = {}) {
  return {
    blocks: [
      { kind: "markdown", text: "The harbor theme won [S1].", cites: ["S1"] },
    ],
    content: "The harbor theme won [S1].",
    cites: [SAMPLE_CITE],
    trace: {
      scope: { kind: "meeting", id: "m1" },
      intent: null,
      router: "skipped",
      steps: [],
      calls: 1,
      sources_dropped: [],
      history_turns_dropped: 0,
      source_tokens: 80,
    },
    modelId: "fake-model",
    provider: "server",
    runId: "run-from-engine",
    ms: 120,
    ...over,
  };
}

function seedMeeting(id = "m1", folderId: string | null = null) {
  db()
    .prepare(
      `INSERT INTO meetings (id, title, status, started_at, created_at, folder_id)
       VALUES (?, 'Launch review', 'summarized', 1000, 1000, ?)`,
    )
    .run(id, folderId);
}

async function newThread(meetingId = "m1"): Promise<string> {
  const res = await jsonRequest(app, "POST", "/api/chat/threads", {
    scope: { kind: "meeting", id: meetingId },
  });
  expect(res.status).toBe(200);
  return ((await res.json()) as { thread: { id: string } }).thread.id;
}

const askJson = (threadId: string, question: string) =>
  app.request(`/api/chat/threads/${threadId}/messages`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ question }),
  });

const askStream = (threadId: string, question: string, signal?: AbortSignal) =>
  app.request(`/api/chat/threads/${threadId}/stream`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ question }),
    ...(signal ? { signal } : {}),
  });

async function readSseEvents(res: Response): Promise<ChatStreamEvent[]> {
  const raw = await res.text();
  const events: ChatStreamEvent[] = [];
  for (const chunk of raw.split("\n\n")) {
    const dataLine = chunk.split("\n").find((line) => line.startsWith("data:"));
    if (!dataLine) continue;
    const json = dataLine.slice(5).trim();
    if (!json) continue;
    events.push(chatStreamEventSchema.parse(JSON.parse(json)));
  }
  return events;
}

beforeEach(() => {
  db().exec("DELETE FROM chat_threads");
  db().exec("DELETE FROM llm_runs WHERE scope = 'chat'");
  resetMeetingTables();
  deleteSetting(SETTINGS_KEYS.meetingChatEnabled);
  engine.runAskTurn.mockReset();
  __resetLlmLanesForTests();
  __clearModeCacheForTests();
  seedTestModel();
  seedMeeting();
});

describe("threads & scope-size", () => {
  it("creates a thread, lists it, renames it, and reads its detail", async () => {
    const id = await newThread();
    const list = await app.request("/api/chat/threads?meeting_id=m1");
    expect(list.status).toBe(200);
    const body = (await list.json()) as { threads: unknown[] };
    expect(body.threads).toHaveLength(1);
    expect(chatThreadSchema.parse(body.threads[0]).id).toBe(id);

    const renamed = await jsonRequest(app, "PATCH", `/api/chat/threads/${id}`, {
      title: "Custom chat name",
    });
    expect(renamed.status).toBe(200);
    expect(
      ((await renamed.json()) as { thread: { title: string } }).thread.title,
    ).toBe("Custom chat name");

    const detail = await app.request(`/api/chat/threads/${id}`);
    expect(detail.status).toBe(200);
    const parsed = chatThreadDetailSchema.parse(await detail.json());
    expect(parsed.thread.id).toBe(id);
    expect(parsed.messages).toEqual([]);
    expect(parsed.pending).toBe(false);
    expect(parsed.streaming_text).toBeNull();
  });

  it("counts child folders in GET /scope-size", async () => {
    db()
      .prepare(
        "INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES ('f-parent','Work',NULL,NULL,1,1)",
      )
      .run();
    db()
      .prepare(
        "INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES ('f-child','Design',NULL,'f-parent',1,1)",
      )
      .run();
    seedMeeting("m2", "f-parent");
    seedMeeting("m3", "f-child");
    const res = await app.request("/api/chat/scope-size?folder_id=f-parent");
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ meetings: 2 });
  });

  it("answers 404 for unknown threads and scopes", async () => {
    expect((await app.request("/api/chat/threads/nope")).status).toBe(404);
    expect((await app.request("/api/chat/threads/nope/stream")).status).toBe(
      404,
    );
    expect(
      (await app.request("/api/chat/threads/nope/stop", { method: "POST" }))
        .status,
    ).toBe(404);
    expect((await askStream("nope", "hi")).status).toBe(404);
  });

  it("creates threads for folder and all scopes separately", async () => {
    db()
      .prepare(
        "INSERT INTO meeting_folders (id, name, description, created_at, updated_at) VALUES ('f1','Harbor',NULL,1,1)",
      )
      .run();
    const mThread = await newThread();
    const fRes = await jsonRequest(app, "POST", "/api/chat/threads", {
      scope: { kind: "folder", id: "f1" },
    });
    expect(fRes.status).toBe(200);
    const aRes = await jsonRequest(app, "POST", "/api/chat/threads", {
      scope: { kind: "all" },
    });
    expect(aRes.status).toBe(200);
    const allList = (await (
      await app.request("/api/chat/threads?all=1")
    ).json()) as { threads: { id: string }[] };
    expect(allList.threads).toHaveLength(1);
    const mList = (await (
      await app.request("/api/chat/threads?meeting_id=m1")
    ).json()) as { threads: { id: string }[] };
    expect(mList.threads.map((t) => t.id)).toEqual([mThread]);
  });
});

describe("gates on /stream and /messages", () => {
  it("returns 409 off when meeting_chat_enabled is not true", async () => {
    const id = await newThread();
    const res = await askStream(id, "What did we decide?");
    expect(res.status).toBe(409);
    expect(chatGateErrorSchema.parse(await res.json()).reason).toBe("off");
    expect(engine.runAskTurn).not.toHaveBeenCalled();
  });

  it("returns 409 no_model and leaves no orphaned user message", async () => {
    writeSetting(SETTINGS_KEYS.meetingChatEnabled, "true");
    db().exec("DELETE FROM model_configs WHERE type = 'llm'");
    const id = await newThread();
    const res = await askStream(id, "What did we decide?");
    expect(res.status).toBe(409);
    expect(chatGateErrorSchema.parse(await res.json()).reason).toBe("no_model");
    const detail = chatThreadDetailSchema.parse(
      await (await app.request(`/api/chat/threads/${id}`)).json(),
    );
    expect(detail.messages).toEqual([]);
  });

  it("returns 409 provider_not_ready for missing cloud key", async () => {
    writeSetting(SETTINGS_KEYS.meetingChatEnabled, "true");
    db().exec("DELETE FROM model_configs WHERE type = 'llm'");
    db()
      .prepare(
        `INSERT INTO model_configs (provider, model_id, model_name, type, is_default)
         VALUES ('openai', 'gpt-4o-mini', 'gpt-4o-mini', 'llm', 1)`,
      )
      .run();
    const id = await newThread();
    const res = await askStream(id, "Hello");
    expect(res.status).toBe(409);
    expect(chatGateErrorSchema.parse(await res.json()).reason).toBe(
      "provider_not_ready",
    );
  });
});

describe("SSE streaming, reattach, Stop, and persistence", () => {
  it("streams user, status, sources, delta, done and saves markdown message", async () => {
    writeSetting(SETTINGS_KEYS.meetingChatEnabled, "true");
    engine.runAskTurn.mockImplementation(async (input: AskTurnInput) => {
      await Promise.resolve();
      input.onEvent?.({ type: "status", stage: "reading", detail: null });
      input.onEvent?.({ type: "sources", cites: [SAMPLE_CITE] });
      input.onEvent?.({ type: "status", stage: "thinking", detail: null });
      input.onEvent?.({ type: "delta", text: "The harbor " });
      input.onEvent?.({ type: "delta", text: "theme won [S1]." });
      return turnResult();
    });

    const id = await newThread();
    const res = await askStream(id, "Which theme won?");
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toContain("text/event-stream");

    const events = await readSseEvents(res);
    expect(events.map((e) => e.type)).toEqual([
      "user",
      "status",
      "sources",
      "status",
      "delta",
      "delta",
      "done",
    ]);
    const doneEv = events.at(-1);
    expect(doneEv?.type).toBe("done");
    if (doneEv?.type === "done") {
      expect(doneEv.assistant.blocks[0]?.kind).toBe("markdown");
      expect(doneEv.assistant.cites).toHaveLength(1);
    }

    const detail = chatThreadDetailSchema.parse(
      await (await app.request(`/api/chat/threads/${id}`)).json(),
    );
    expect(detail.pending).toBe(false);
    expect(detail.messages.map((m) => [m.role, m.content])).toEqual([
      ["user", "Which theme won?"],
      ["assistant", "The harbor theme won [S1]."],
    ]);
  });

  it("GET /stream returns 204 when idle and replays active state when running", async () => {
    writeSetting(SETTINGS_KEYS.meetingChatEnabled, "true");
    const id = await newThread();
    expect((await app.request(`/api/chat/threads/${id}/stream`)).status).toBe(
      204,
    );

    let release!: () => void;
    const gate = new Promise<void>((r) => {
      release = r;
    });
    let started!: () => void;
    const startedPromise = new Promise<void>((r) => {
      started = r;
    });

    engine.runAskTurn.mockImplementation(async (input: AskTurnInput) => {
      input.onEvent?.({ type: "sources", cites: [SAMPLE_CITE] });
      input.onEvent?.({ type: "delta", text: "Partial " });
      started();
      await gate;
      input.onEvent?.({ type: "delta", text: "done." });
      return turnResult({
        content: "Partial done.",
        blocks: [{ kind: "markdown", text: "Partial done.", cites: ["S1"] }],
      });
    });

    // Detach first client early after turn begins streaming
    const ac = new AbortController();
    const firstReq = Promise.resolve(
      askStream(id, "Keep going?", ac.signal),
    ).catch(() => null);
    await startedPromise;
    ac.abort();
    await firstReq;

    // Poll thread detail while pending -> exposes streaming_text & streaming_cites
    const midDetail = chatThreadDetailSchema.parse(
      await (await app.request(`/api/chat/threads/${id}`)).json(),
    );
    expect(midDetail.pending).toBe(true);
    expect(midDetail.streaming_text).toBe("Partial ");
    expect(midDetail.streaming_cites).toHaveLength(1);

    // Concurrent new turn gets 409 busy
    const busyRes = await askStream(id, "Another?");
    expect(busyRes.status).toBe(409);
    expect(chatGateErrorSchema.parse(await busyRes.json()).reason).toBe("busy");

    // Reattach via GET /stream, read the replayed Partial chunk before releasing
    const reattachRes = await app.request(`/api/chat/threads/${id}/stream`);
    expect(reattachRes.status).toBe(200);
    const reader = reattachRes.body!.getReader();
    const decoder = new TextDecoder();
    let raw = "";
    while (!raw.includes('"Partial "')) {
      const { value, done } = await reader.read();
      if (done) break;
      raw += decoder.decode(value, { stream: true });
    }
    release();
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      raw += decoder.decode(value, { stream: true });
    }
    raw += decoder.decode();
    const replayed: ChatStreamEvent[] = [];
    for (const chunk of raw.split("\n\n")) {
      const dataLine = chunk
        .split("\n")
        .find((line) => line.startsWith("data:"));
      if (!dataLine) continue;
      const json = dataLine.slice(5).trim();
      if (json) replayed.push(chatStreamEventSchema.parse(JSON.parse(json)));
    }
    expect(
      replayed.some((e) => e.type === "delta" && e.text === "Partial "),
    ).toBe(true);
    expect(replayed.some((e) => e.type === "delta" && e.text === "done.")).toBe(
      true,
    );
    expect(replayed.at(-1)?.type).toBe("done");

    // Final message was persisted in SQLite despite the initial client disconnecting
    const after = chatThreadDetailSchema.parse(
      await (await app.request(`/api/chat/threads/${id}`)).json(),
    );
    expect(after.pending).toBe(false);
    expect(after.messages.map((m) => m.content)).toEqual([
      "Keep going?",
      "Partial done.",
    ]);
  });

  it("POST /threads/:id/stop aborts the running turn and preserves partial answer", async () => {
    writeSetting(SETTINGS_KEYS.meetingChatEnabled, "true");
    let sawSignal!: (signal: AbortSignal) => void;
    const ready = new Promise<AbortSignal>((r) => {
      sawSignal = r;
    });

    engine.runAskTurn.mockImplementation(
      (input: AskTurnInput) =>
        new Promise((resolve) => {
          input.onEvent?.({ type: "delta", text: "Halfway answer" });
          sawSignal(input.signal);
          input.signal.addEventListener("abort", () => {
            resolve(
              turnResult({
                content: "Halfway answer",
                blocks: [
                  { kind: "markdown", text: "Halfway answer", cites: [] },
                ],
                cites: [],
              }),
            );
          });
        }),
    );

    const id = await newThread();
    const streamPromise = askStream(id, "Long question");
    const sig = await ready;
    expect(sig.aborted).toBe(false);

    const stopRes = await app.request(`/api/chat/threads/${id}/stop`, {
      method: "POST",
    });
    expect(stopRes.status).toBe(200);
    expect(sig.aborted).toBe(true);

    const events = await readSseEvents(await streamPromise);
    const done = events.find((e) => e.type === "done");
    expect(done?.type).toBe("done");
    if (done?.type === "done") {
      expect(done.assistant.content).toBe("Halfway answer");
    }
  });

  it("POST /threads/:id/messages keeps JSON compatibility", async () => {
    writeSetting(SETTINGS_KEYS.meetingChatEnabled, "true");
    engine.runAskTurn.mockResolvedValue(turnResult());
    const id = await newThread();
    const res = await askJson(id, "Which theme won?");
    expect(res.status).toBe(200);
    const reply = chatAskReplySchema.parse(await res.json());
    expect(reply.user.content).toBe("Which theme won?");
    expect(reply.assistant.content).toBe("The harbor theme won [S1].");
  });
});
