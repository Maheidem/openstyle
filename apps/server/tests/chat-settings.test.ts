// Ask settings + native tools env flag on the MLX LLM worker.
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SETTINGS_KEYS } from "@openstyle/validations";
import {
  afterAll,
  afterEach,
  beforeAll,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  FAKE_LLM_WORKER_SOURCE,
  writeFakeLlmWorker,
} from "./helpers/fake-llm-worker.js";
import { jsonRequest } from "./helpers/http.js";

vi.mock("../src/lib/mlx-asr/constants.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/lib/mlx-asr/constants.js")>()),
  isAppleSiliconMac: () => true,
}));

import createApp from "../src/index.js";
import { readChatSettings } from "../src/lib/chat/settings.js";
import { deleteSetting, writeSetting } from "../src/lib/db.js";
import { hfRepoCacheDir } from "../src/lib/mlx-asr/constants.js";
import { getMlxLlmModel } from "../src/lib/mlx-llm/constants.js";
import {
  ensureMlxLlmWorker,
  stopMlxLlmWorker,
} from "../src/lib/mlx-llm/server.js";

const app = createApp();
const K = SETTINGS_KEYS;

afterEach(() => {
  deleteSetting(K.meetingChatEnabled);
  deleteSetting(K.chatHotkey);
});

describe("readChatSettings", () => {
  it("returns enabled=false by default", () => {
    expect(readChatSettings()).toEqual({ enabled: false });
  });

  it("reads meeting_chat_enabled fresh on each call", () => {
    writeSetting(K.meetingChatEnabled, "true");
    expect(readChatSettings()).toEqual({ enabled: true });
    writeSetting(K.meetingChatEnabled, "false");
    expect(readChatSettings()).toEqual({ enabled: false });
  });
});

describe("PUT /api/settings for Ask keys", () => {
  const put = (key: string, value: string) =>
    jsonRequest(app, "PUT", `/api/settings/${key}`, { value });

  it("saves valid meeting_chat_enabled and chat_hotkey values", async () => {
    expect((await put(K.meetingChatEnabled, "true")).status).toBe(200);
    expect((await put(K.meetingChatEnabled, "false")).status).toBe(200);
    expect((await put(K.chatHotkey, "Control+Alt+J")).status).toBe(200);
    expect((await put(K.chatHotkey, "")).status).toBe(200);
  });

  it("rejects non-boolean meeting_chat_enabled", async () => {
    expect((await put(K.meetingChatEnabled, "yes")).status).toBe(400);
  });
});

describe("native tools flag of the LLM worker", () => {
  let scratch = "";
  let log = "";
  const saved = {
    hf: process.env.HUGGINGFACE_HUB_CACHE,
    worker: process.env.OPENSTYLE_MLX_LLM_WORKER,
    ram: process.env.OPENSTYLE_MLX_LLM_FIT_RAM_GIB,
  };

  beforeAll(() => {
    vi.useRealTimers();
    scratch = mkdtempSync(join(tmpdir(), "openstyle-chat-env-"));
    log = join(scratch, "worker.log");
    process.env.HUGGINGFACE_HUB_CACHE = join(scratch, "hf");
    const path = writeFakeLlmWorker(scratch);
    writeFileSync(
      path,
      FAKE_LLM_WORKER_SOURCE.replace(
        "log({ start: true, args });",
        "log({ start: true, args, native_tools: process.env.OPENSTYLE_MLX_LLM_NATIVE_TOOLS ?? null });",
      ),
      { mode: 0o755 },
    );
    process.env.OPENSTYLE_MLX_LLM_WORKER = path;
    process.env.FAKE_LLM_LOG = log;
    process.env.OPENSTYLE_MLX_LLM_FIT_RAM_GIB = "128";
    const def = getMlxLlmModel("gemma-4-e2b-qat-4bit");
    if (!def) throw new Error("catalog");
    const snap = join(hfRepoCacheDir(def.hfId), "snapshots", "abc123");
    mkdirSync(snap, { recursive: true });
    writeFileSync(join(snap, "config.json"), "{}");
    writeFileSync(join(snap, "model.safetensors"), "w");
  });

  afterEach(async () => {
    await stopMlxLlmWorker();
    delete process.env.OPENSTYLE_MLX_LLM_NATIVE_TOOLS;
  });

  afterAll(() => {
    for (const [key, value] of [
      ["HUGGINGFACE_HUB_CACHE", saved.hf],
      ["OPENSTYLE_MLX_LLM_WORKER", saved.worker],
      ["OPENSTYLE_MLX_LLM_FIT_RAM_GIB", saved.ram],
    ] as const) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    delete process.env.FAKE_LLM_LOG;
    rmSync(scratch, { recursive: true, force: true });
  });

  async function startedFlag(): Promise<string | null> {
    if (existsSync(log)) rmSync(log);
    await ensureMlxLlmWorker("gemma-4-e2b-qat-4bit");
    const starts = readFileSync(log, "utf8")
      .split("\n")
      .filter(Boolean)
      .map(
        (l) =>
          JSON.parse(l) as { start?: boolean; native_tools?: string | null },
      )
      .filter((e) => e.start);
    expect(starts).toHaveLength(1);
    return starts[0]?.native_tools ?? null;
  }

  it("passes the flag when the Ask tab is on", async () => {
    writeSetting(K.meetingChatEnabled, "true");
    expect(await startedFlag()).toBe("1");
  });

  it("passes no flag when the Ask tab is off", async () => {
    expect(await startedFlag()).toBeNull();
  });

  it("a change while the worker runs applies at the next start", async () => {
    writeSetting(K.meetingChatEnabled, "true");
    expect(await startedFlag()).toBe("1");
    writeSetting(K.meetingChatEnabled, "false");
    await stopMlxLlmWorker();
    expect(await startedFlag()).toBeNull();
  });
});
