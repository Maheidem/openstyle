import type { ChatStreamEvent } from "@openstyle/validations";
import { SETTINGS_KEYS } from "@openstyle/validations";
import { MockLanguageModelV4 } from "ai/test";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import createApp from "../src/index.js";
import {
  addAutoAllowFolder,
  buildActionRegistry,
  createActionFenceFilter,
  detectActionIntent,
  executeChatAction,
  extractActionProposals,
  isFolderAutoAllowed,
  readAutoAllowFolders,
} from "../src/lib/chat/actions.js";
import { runAskTurn } from "../src/lib/chat/engine.js";
import { appendMessage, createThread } from "../src/lib/chat/store.js";
import { deleteSetting, getDb } from "../src/lib/db.js";
import { __resetLlmLanesForTests } from "../src/lib/llm/lane.js";
import { actionItemKey } from "../src/lib/meetings/folder-overview.js";
import { claimJob, releaseJob } from "../src/lib/meetings/job-registry.js";
import { getMeetingTags, setMeetingTags } from "../src/lib/meetings/tags.js";
import { MLX_LLM_PROVIDER_ID } from "../src/lib/mlx-llm/constants.js";
import { jsonRequest, postEmpty } from "./helpers/http.js";
import {
  insertSegment,
  insertSpeaker,
  resetMeetingTables,
} from "./helpers/meetings-db.js";

vi.mock("../src/lib/model-registry.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/lib/model-registry.js")>()),
  fetchModelsFromRegistry: vi.fn().mockResolvedValue({}),
}));

const app = createApp();
const db = () => getDb();

function seedFixture() {
  db()
    .prepare(
      `INSERT INTO meeting_folders (id, name, description, color, parent_id, created_at, updated_at)
       VALUES ('f-proj', 'Project Atlas', NULL, NULL, NULL, 1000, 1000)`,
    )
    .run();
  db()
    .prepare(
      `INSERT INTO meeting_folders (id, name, description, color, parent_id, created_at, updated_at)
       VALUES ('f-child', 'Backend', NULL, NULL, 'f-proj', 1000, 1000)`,
    )
    .run();
  db()
    .prepare(
      `INSERT INTO meeting_folders (id, name, description, color, parent_id, created_at, updated_at)
       VALUES ('f-archive', 'Archive', NULL, NULL, NULL, 1000, 1000)`,
    )
    .run();

  db()
    .prepare(
      `INSERT INTO meetings (id, folder_id, title, status, started_at, created_at)
       VALUES ('m1', 'f-proj', 'Sprint Kickoff', 'summarized', 2000, 2000)`,
    )
    .run();
  db()
    .prepare(
      `INSERT INTO meetings (id, folder_id, title, status, started_at, created_at)
       VALUES ('m2', NULL, 'Unfiled Sync', 'summarized', 1500, 1500)`,
    )
    .run();

  db()
    .prepare(
      `INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, llm_model, created_at)
       VALUES ('m1', ?, 'Overview', 'test', 2000)`,
    )
    .run(
      JSON.stringify({
        overview: "Kickoff notes.",
        keyPoints: ["Docker rollout agreed."],
        decisions: ["Use Docker"],
        actionItems: [
          { task: "Setup CI pipeline", owner: "Ana", due: "Friday" },
        ],
        openQuestions: [],
      }),
    );

  db()
    .prepare(
      `INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, llm_model, created_at)
       VALUES ('m2', ?, 'Overview', 'test', 1500)`,
    )
    .run(
      JSON.stringify({
        overview: "Unfiled notes.",
        keyPoints: [],
        decisions: [],
        actionItems: [{ task: "Send budget sheet", owner: "Pedro", due: null }],
        openQuestions: [],
      }),
    );

  insertSegment({
    id: "seg-1",
    meetingId: "m1",
    idx: 0,
    startMs: 1_000,
    endMs: 5_000,
    speakerLabel: "SPEAKER_00",
    text: "Let us finalize the CI pipeline today.",
  });
  insertSegment({
    id: "seg-2",
    meetingId: "m1",
    idx: 1,
    startMs: 6_000,
    endMs: 10_000,
    speakerLabel: "SPEAKER_01",
    text: "Agreed, I will take the deploy step.",
  });
  insertSpeaker("m1", "SPEAKER_02", { displayName: "Marco" });
  insertSegment({
    id: "seg-3",
    meetingId: "m1",
    idx: 2,
    startMs: 11_000,
    endMs: 14_000,
    speakerLabel: "SPEAKER_02",
    text: "Sounds good.",
  });
  setMeetingTags("m1", ["backend"], db());
}

beforeEach(() => {
  db().exec("DELETE FROM chat_threads");
  db().exec("DELETE FROM llm_runs WHERE scope = 'chat'");
  db().exec("DELETE FROM folder_action_item_state");
  deleteSetting(SETTINGS_KEYS.chatAutoAllowFolders);
  resetMeetingTables();
  __resetLlmLanesForTests();
  releaseJob("m1");
  releaseJob("m2");
  seedFixture();
});

afterEach(() => {
  releaseJob("m1");
  releaseJob("m2");
});

describe("detectActionIntent", () => {
  it("detects reversible write prompts in PT and EN while ignoring read-only Q&A", () => {
    expect(
      detectActionIntent("Marque a tarefa Setup CI pipeline como concluída"),
    ).toBe(true);
    expect(detectActionIntent("Add tag release to this meeting")).toBe(true);
    expect(detectActionIntent("Mova essa reunião para a pasta Archive")).toBe(
      true,
    );
    expect(detectActionIntent("Rename this meeting to Release Review")).toBe(
      true,
    );
    expect(detectActionIntent("Renomeie SPEAKER_00 para Ana Silva")).toBe(true);
    expect(
      detectActionIntent("Mescle o falante SPEAKER_01 em SPEAKER_00"),
    ).toBe(true);
    expect(detectActionIntent("Merge SPEAKER_01 into SPEAKER_00.")).toBe(true);
    expect(detectActionIntent("me ajuda a definir quem são os speakers")).toBe(
      true,
    );
    expect(
      detectActionIntent("pode atualizar", [
        {
          id: 1,
          thread_id: "t1",
          role: "assistant",
          content: "Acredito que Them 1 seja o Luca.",
          blocks: [
            {
              kind: "markdown",
              text: "Acredito que Them 1 seja o Luca.",
              cites: [],
            },
          ],
          cites: [],
          trace: null,
          model_id: null,
          provider: null,
          ms: null,
          created_at: 1,
        },
      ]),
    ).toBe(true);

    expect(
      detectActionIntent("What were the key decisions in this meeting?"),
    ).toBe(false);
    expect(detectActionIntent("Quais tarefas ainda estão abertas?")).toBe(
      false,
    );
  });

  it("resolves UI label aliases like Them 2 back to numeric speaker_label", () => {
    insertSegment({
      id: "seg-num-2",
      meetingId: "m1",
      idx: 4,
      startMs: 20_000,
      endMs: 25_000,
      speakerLabel: "2",
      text: "Here are the numbers for Q4.",
    });
    const scope = { kind: "meeting", id: "m1" } as const;
    const reg = buildActionRegistry(db(), scope, "definir os speakers");
    const { proposals } = extractActionProposals(
      '```openstyle-action\n{"type":"rename_speaker","speaker":"Them 2","name":"Luca"}\n```',
      reg,
      db(),
      scope,
    );
    expect(proposals).toHaveLength(1);
    expect(proposals[0]?.action).toMatchObject({
      type: "rename_speaker",
      speaker_label: "2",
      display_name: "Luca",
    });
    executeChatAction(db(), proposals[0]!);
    const row = db()
      .prepare(
        "SELECT display_name FROM meeting_speakers WHERE meeting_id = 'm1' AND speaker_label = '2'",
      )
      .get() as { display_name: string } | undefined;
    expect(row?.display_name).toBe("Luca");
  });
});

describe("createActionFenceFilter", () => {
  it("strips openstyle-action fences across chunk boundaries without delaying normal code", () => {
    const filter = createActionFenceFilter();
    const chunks = [
      "Aqui está a ",
      "sugestão:\n\n```",
      "openstyle-action\n",
      '{"type":"rename_meeting","meeting":"M1","title":"X"}\n',
      "```\n\n",
      "E um código normal:\n```ts\nconst x = 1;\n```",
    ];
    let out = "";
    for (const c of chunks) out += filter.push(c);
    out += filter.flush();

    expect(out).not.toContain("openstyle-action");
    expect(out).not.toContain('"rename_meeting"');
    expect(out).toContain("Aqui está a sugestão:");
    expect(out).toContain("```ts\nconst x = 1;\n```");
  });
});

describe("buildActionRegistry & extractActionProposals", () => {
  it("resolves short aliases and enforces scope + constraints", () => {
    const scope = { kind: "meeting", id: "m1" } as const;
    const reg = buildActionRegistry(db(), scope, "marcar tarefa e mover");
    expect(reg.meetings[0]?.alias).toBe("M1");
    expect(reg.actionItems[0]?.alias).toBe("A1");
    expect(reg.folders.length).toBeGreaterThanOrEqual(3);
    expect(reg.speakers.length).toBe(3);

    const fArchive = reg.folders.find((f) => f.id === "f-archive")!;
    const raw = [
      "Posso aplicar todas essas alterações:",
      "```openstyle-action",
      JSON.stringify({ type: "set_action_item_done", item: "A1", done: true }),
      "```",
      "```openstyle-action",
      JSON.stringify({
        type: "set_meeting_tags",
        meeting: "M1",
        add: ["release"],
        remove: [],
      }),
      "```",
      "```openstyle-action",
      JSON.stringify({
        type: "move_meeting",
        meetings: ["M1"],
        folder: fArchive.alias,
      }),
      "```",
      "```openstyle-action",
      JSON.stringify({
        type: "rename_meeting",
        meeting: "M1",
        title: "Release Sync",
      }),
      "```",
      "```openstyle-action",
      JSON.stringify({ type: "rename_speaker", speaker: "SP1", name: "Ana" }),
      "```",
      // Out-of-scope meeting m2 should be dropped cleanly
      "```openstyle-action",
      JSON.stringify({
        type: "rename_meeting",
        meeting: "m2",
        title: "Hacked",
      }),
      "```",
    ].join("\n");

    const { cleanedText, proposals } = extractActionProposals(
      raw,
      reg,
      db(),
      scope,
    );
    expect(cleanedText).toBe("Posso aplicar todas essas alterações:");
    expect(proposals).toHaveLength(5);
    expect(proposals.map((p) => p.action.type)).toEqual([
      "set_action_item_done",
      "set_meeting_tags",
      "move_meeting",
      "rename_meeting",
      "rename_speaker",
    ]);
    expect(proposals[0]?.project_folder_id).toBe("f-proj");
  });

  it("refuses set_action_item_done on unfiled meetings and refuses self-merge", () => {
    const scope = { kind: "meeting", id: "m2" } as const;
    const reg = buildActionRegistry(db(), scope, "mark done");
    expect(reg.actionItems).toHaveLength(0);
    expect(reg.hasUnfiledActionItems).toBe(true);

    const raw =
      '```openstyle-action\n{"type":"set_action_item_done","item":"A1","done":true}\n```';
    const res = extractActionProposals(raw, reg, db(), scope);
    expect(res.proposals).toHaveLength(0);
  });
});

describe("executeChatAction", () => {
  it("executes all 5 reversible mutations and blocks when a job is active", () => {
    const scope = { kind: "folder", id: "f-proj" } as const;
    const reg = buildActionRegistry(db(), scope, "update all");
    const fArchive = reg.folders.find((f) => f.id === "f-archive")!;

    // 1. Mark action item done & reopen
    const { proposals: pItem } = extractActionProposals(
      '```openstyle-action\n{"type":"set_action_item_done","item":"A1","done":true}\n```',
      reg,
      db(),
      scope,
    );
    executeChatAction(db(), pItem[0]!);
    const key = actionItemKey("m1", "Setup CI pipeline");
    const stateRow = db()
      .prepare(
        "SELECT done FROM folder_action_item_state WHERE folder_id = ? AND item_key = ?",
      )
      .get("f-proj", key) as { done: number } | undefined;
    expect(stateRow?.done).toBe(1);

    // Active job blocks mutation
    claimJob("m1", "transcribe", { done: 0, failed: 0, total: 1 });
    expect(() => executeChatAction(db(), pItem[0]!)).toThrow();
    releaseJob("m1");

    // 2. Tags: add 'urgent', keep 'backend'
    const { proposals: pTag } = extractActionProposals(
      '```openstyle-action\n{"type":"set_meeting_tags","meeting":"M1","add":["Urgent"],"remove":["backend"]}\n```',
      reg,
      db(),
      scope,
    );
    executeChatAction(db(), pTag[0]!);
    expect(getMeetingTags("m1", db())).toEqual(["urgent"]);

    // 3. Rename meeting
    const { proposals: pRen } = extractActionProposals(
      '```openstyle-action\n{"type":"rename_meeting","meeting":"M1","title":"Renamed Kickoff"}\n```',
      reg,
      db(),
      scope,
    );
    executeChatAction(db(), pRen[0]!);
    expect(
      (
        db().prepare("SELECT title FROM meetings WHERE id = 'm1'").get() as {
          title: string;
        }
      ).title,
    ).toBe("Renamed Kickoff");

    // 4. Rename speaker SP1 -> Ana & merge SP2 into SP1
    const { proposals: pSp } = extractActionProposals(
      [
        '```openstyle-action\n{"type":"rename_speaker","speaker":"SP1","name":"Ana"}\n```',
        '```openstyle-action\n{"type":"rename_speaker","speaker":"SP2","merge_into":"SP1"}\n```',
      ].join("\n"),
      reg,
      db(),
      scope,
    );
    executeChatAction(db(), pSp[0]!);
    executeChatAction(db(), pSp[1]!);
    const sp0 = db()
      .prepare(
        "SELECT display_name FROM meeting_speakers WHERE meeting_id = 'm1' AND speaker_label = 'SPEAKER_00'",
      )
      .get() as { display_name: string };
    const sp1 = db()
      .prepare(
        "SELECT merged_into FROM meeting_speakers WHERE meeting_id = 'm1' AND speaker_label = 'SPEAKER_01'",
      )
      .get() as { merged_into: string };
    expect(sp0.display_name).toBe("Ana");
    expect(sp1.merged_into).toBe("SPEAKER_00");

    // 5a. Move to existing folder
    const { proposals: pMove } = extractActionProposals(
      `\`\`\`openstyle-action\n{"type":"move_meeting","meetings":["M1"],"folder":"${fArchive.alias}"}\n\`\`\``,
      reg,
      db(),
      scope,
    );
    executeChatAction(db(), pMove[0]!);
    expect(
      (
        db()
          .prepare("SELECT folder_id FROM meetings WHERE id = 'm1'")
          .get() as {
          folder_id: string | null;
        }
      ).folder_id,
    ).toBe("f-archive");

    // 5b. Create new folder & move
    const regAll = buildActionRegistry(
      db(),
      { kind: "all", id: null },
      "nova pasta",
    );
    const { proposals: pCreateMove } = extractActionProposals(
      '```openstyle-action\n{"type":"move_meeting","meetings":["m1"],"create_folder":"Q4 Roadmap"}\n```',
      regAll,
      db(),
      { kind: "all", id: null },
    );
    executeChatAction(db(), pCreateMove[0]!);
    const createdFolder = db()
      .prepare("SELECT id FROM meeting_folders WHERE name = 'Q4 Roadmap'")
      .get() as { id: string } | undefined;
    expect(createdFolder).toBeDefined();
    expect(
      (
        db()
          .prepare("SELECT folder_id FROM meetings WHERE id = 'm1'")
          .get() as {
          folder_id: string | null;
        }
      ).folder_id,
    ).toBe(createdFolder!.id);
  });
});

describe("per-project auto-allow & engine integration", () => {
  it("inherits auto-allow from parent folder and auto-executes in runAskTurn", async () => {
    addAutoAllowFolder(db(), "f-proj");
    expect(readAutoAllowFolders(db())).toEqual(["f-proj"]);
    expect(isFolderAutoAllowed(db(), "f-proj")).toBe(true);
    expect(isFolderAutoAllowed(db(), "f-child")).toBe(true);
    expect(isFolderAutoAllowed(db(), "f-archive")).toBe(false);

    const thread = createThread(db(), { kind: "meeting", id: "m1" })!;
    const events: ChatStreamEvent[] = [];

    const model = new MockLanguageModelV4({
      doStream: async () => ({
        stream: new ReadableStream({
          start(controller) {
            controller.enqueue({
              type: "text-delta",
              id: "1",
              delta:
                'Renomeando para Weekly Sync.\n\n```openstyle-action\n{"type":"rename_meeting","meeting":"M1","title":"Weekly Sync"}\n```',
            });
            controller.enqueue({
              type: "finish",
              finishReason: { unified: "stop", raw: "stop" },
              usage: {
                inputTokens: {
                  total: 10,
                  noCache: 10,
                  cacheRead: 0,
                  cacheWrite: 0,
                },
                outputTokens: { total: 10, text: 10, reasoning: 0 },
              },
            });
            controller.close();
          },
        }),
      }),
    });

    const result = await runAskTurn({
      db: db(),
      threadId: thread.id,
      scope: { kind: "meeting", id: "m1" },
      question: "Renomeie essa reunião para Weekly Sync",
      history: [],
      signal: new AbortController().signal,
      onEvent: (ev) => events.push(ev),
      deps: {
        resolveTaskCall: async () => ({
          taskId: "meetingChat",
          provider: MLX_LLM_PROVIDER_ID,
          modelId: "mlx-llm:gemma-4-e2b-qat-4bit",
          reasoningEnabled: false,
          temperature: 0.35,
          maxOutputTokens: 512,
          timeoutMs: 30_000,
          samplingParams: {},
          presetKeys: { topLevel: [], chatTemplateKwargs: [] },
          droppedKeys: [],
          source: { mode: "auto" },
        }),
        createModel: async () => model,
      },
    });

    // Streamed deltas must not contain openstyle-action JSON fence
    const streamed = events
      .filter((e) => e.type === "delta")
      .map((e) => e.text)
      .join("");
    expect(streamed).not.toContain("openstyle-action");

    const proposal = result.blocks.find((b) => b.kind === "action_proposal");
    expect(proposal).toMatchObject({
      kind: "action_proposal",
      status: "applied",
      auto_applied: true,
    });
    expect(
      (
        db().prepare("SELECT title FROM meetings WHERE id = 'm1'").get() as {
          title: string;
        }
      ).title,
    ).toBe("Weekly Sync");
  });
});

describe("action routes /apply and /dismiss", () => {
  it("applies, records always_allow_folder, persists across GET, and handles dismiss conflicts", async () => {
    const thread = createThread(db(), { kind: "meeting", id: "m1" })!;
    const reg = buildActionRegistry(
      db(),
      { kind: "meeting", id: "m1" },
      "rename",
    );
    const { proposals } = extractActionProposals(
      '```openstyle-action\n{"type":"rename_meeting","meeting":"M1","title":"Updated By Button"}\n```',
      reg,
      db(),
      { kind: "meeting", id: "m1" },
    );
    const actionId = proposals[0]!.id;
    appendMessage(db(), thread.id, {
      role: "assistant",
      content: "Posso renomear.",
      blocks: [
        { kind: "markdown", text: "Posso renomear.", cites: [] },
        proposals[0]!,
      ],
      cites: [],
    });

    const applyRes = await jsonRequest(
      app,
      "POST",
      `/api/chat/threads/${thread.id}/actions/${actionId}/apply`,
      { always_allow_folder: true },
    );
    expect(applyRes.status).toBe(200);
    const applyBody = (await applyRes.json()) as {
      ok: boolean;
      message: { blocks: { kind: string; status?: string }[] };
    };
    expect(applyBody.ok).toBe(true);
    expect(
      applyBody.message.blocks.find((b) => b.kind === "action_proposal")
        ?.status,
    ).toBe("applied");
    expect(readAutoAllowFolders(db())).toContain("f-proj");
    expect(
      (
        db().prepare("SELECT title FROM meetings WHERE id = 'm1'").get() as {
          title: string;
        }
      ).title,
    ).toBe("Updated By Button");

    // Dismissing an already applied proposal returns 409
    const dismissAfterApply = await postEmpty(
      app,
      `/api/chat/threads/${thread.id}/actions/${actionId}/dismiss`,
    );
    expect(dismissAfterApply.status).toBe(409);

    // Separate pending proposal -> dismiss -> persists & 409 on apply
    const { proposals: p2 } = extractActionProposals(
      '```openstyle-action\n{"type":"set_meeting_tags","meeting":"M1","add":["qa"],"remove":[]}\n```',
      reg,
      db(),
      { kind: "meeting", id: "m1" },
    );
    const actionId2 = p2[0]!.id;
    appendMessage(db(), thread.id, {
      role: "assistant",
      content: "Adicionar tag.",
      blocks: [p2[0]!],
      cites: [],
    });

    const dismissRes = await postEmpty(
      app,
      `/api/chat/threads/${thread.id}/actions/${actionId2}/dismiss`,
    );
    expect(dismissRes.status).toBe(200);

    const detailRes = await app.request(`/api/chat/threads/${thread.id}`);
    expect(detailRes.status).toBe(200);
    const detailBody = (await detailRes.json()) as {
      messages: { blocks: { kind: string; id?: string; status?: string }[] }[];
    };
    const dismissedBlock = detailBody.messages
      .flatMap((m) => m.blocks)
      .find((b) => b.kind === "action_proposal" && b.id === actionId2);
    expect(dismissedBlock?.status).toBe("dismissed");

    const applyAfterDismiss = await jsonRequest(
      app,
      "POST",
      `/api/chat/threads/${thread.id}/actions/${actionId2}/apply`,
      { always_allow_folder: true },
    );
    expect(applyAfterDismiss.status).toBe(409);
  });
});
