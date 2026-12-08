/**
 * I4b (specs/meeting-transcription-v2.md §3.6): the aligner helper's
 * language mapping and the automatic-download gate.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import createApp from "../src/index.js";
import { deleteSetting, getDb, writeSetting } from "../src/lib/db.js";
import {
  _resetAlignerDownloadFlag,
  ALIGNER_SUPPORTED_LANGUAGES,
  alignerLanguageFor,
  maybeStartAlignerDownload,
  shouldStartAlignerDownload,
} from "../src/lib/mlx-asr/aligner.js";

// The gate's platform inputs are host-dependent (Apple silicon + MLX
// runtime); force them on so the once-flag test is platform-neutral
// (Linux CI has neither). Everything else in those modules stays real.
vi.mock("../src/lib/mlx-asr/constants.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/lib/mlx-asr/constants.js")>()),
  isAppleSiliconMac: () => true,
}));
vi.mock("../src/lib/mlx-asr/server.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/lib/mlx-asr/server.js")>()),
  canRunMlxAsr: () => true,
}));

describe("aligner language mapping (I4b, §3.6)", () => {
  it("maps the app's codes to the aligner's 11 names", () => {
    // The 11 names come from the model's config.json support_languages
    // (checked 2026-10-07) and must stay the source of truth.
    expect(ALIGNER_SUPPORTED_LANGUAGES).toHaveLength(11);
    // Portuguese IS supported — the owner's meetings mix it with English.
    expect(alignerLanguageFor("pt")).toBe("Portuguese");
    expect(alignerLanguageFor("pt-PT")).toBe("Portuguese");
    expect(alignerLanguageFor("en")).toBe("English");
    expect(alignerLanguageFor("ES")).toBe("Spanish");
    expect(alignerLanguageFor("de")).toBe("German");
    expect(alignerLanguageFor("fr")).toBe("French");
    expect(alignerLanguageFor("it")).toBe("Italian");
    expect(alignerLanguageFor("ru")).toBe("Russian");
    expect(alignerLanguageFor("ja")).toBe("Japanese");
    expect(alignerLanguageFor("ko")).toBe("Korean");
    expect(alignerLanguageFor("zh")).toBe("Chinese");
    expect(alignerLanguageFor("zh-CN")).toBe("Chinese");
    expect(alignerLanguageFor("yue")).toBe("Cantonese");
  });

  it("is null for languages the aligner does not cover", () => {
    expect(alignerLanguageFor("nl")).toBeNull();
    expect(alignerLanguageFor("tr")).toBeNull();
    expect(alignerLanguageFor("")).toBeNull();
  });
});

describe("shouldStartAlignerDownload (I4b, §3.6 step 1)", () => {
  const base = {
    appleSilicon: true,
    canRun: true,
    diarizationOn: true,
    hasMeeting: true,
    alreadyStarted: false,
  };

  it("starts only on Apple silicon with the runtime, diarization on, a meeting, and once", () => {
    expect(shouldStartAlignerDownload(base)).toBe(true);
    expect(shouldStartAlignerDownload({ ...base, appleSilicon: false })).toBe(
      false,
    );
    expect(shouldStartAlignerDownload({ ...base, canRun: false })).toBe(false);
    expect(shouldStartAlignerDownload({ ...base, diarizationOn: false })).toBe(
      false,
    );
    expect(shouldStartAlignerDownload({ ...base, hasMeeting: false })).toBe(
      false,
    );
    expect(shouldStartAlignerDownload({ ...base, alreadyStarted: true })).toBe(
      false,
    );
    expect(
      shouldStartAlignerDownload({ ...base, nativeWordTimestamps: true }),
    ).toBe(false);
  });
});

function setDefaultVoice(provider: string, modelId: string): void {
  const db = getDb();
  db.prepare("DELETE FROM model_configs WHERE type = 'voice'").run();
  db.prepare(
    `INSERT INTO model_configs (provider, model_id, model_name, type, is_default)
     VALUES (?, ?, 'Voice', 'voice', 1)`,
  ).run(provider, modelId);
}

describe("maybeStartAlignerDownload (I4b, §3.6 step 1)", () => {
  beforeEach(() => {
    _resetAlignerDownloadFlag();
    deleteSetting("meeting_stt_model");
    getDb().prepare("DELETE FROM model_configs WHERE type = 'voice'").run();
    getDb().prepare("DELETE FROM meetings").run();
  });

  it("starts the download once and never twice (the once flag)", () => {
    // Seed a meeting row so the "a meeting exists" gate input is true
    // (the test DB is otherwise empty); diarization is default-on.
    getDb()
      .prepare(
        "INSERT INTO meetings (id, status, audio_dir, duration_ms) VALUES (?, 'recorded', ?, 1000)",
      )
      .run("aligner-test-meeting", "/tmp");
    const calls: string[] = [];
    const first = maybeStartAlignerDownload({
      download: (id) => {
        calls.push(id);
        return Promise.resolve();
      },
    });
    const second = maybeStartAlignerDownload({
      download: (id) => {
        calls.push(id);
        return Promise.resolve();
      },
    });
    // Synchronously: the flag flips before the download is even called.
    expect(second).toBe(false);
    expect(first).toBe(true); // Apple silicon + runtime + diarization on + meeting
    expect(calls).toEqual(["qwen3-forced-aligner-0.6b-8bit"]);
  });

  it("skips download for Cohere models and starts once switched to a non-Cohere model", () => {
    getDb()
      .prepare(
        "INSERT INTO meetings (id, status, audio_dir, duration_ms) VALUES (?, 'recorded', ?, 1000)",
      )
      .run("cohere-aligner-skip", "/tmp");
    setDefaultVoice("local-mlx", "local-mlx/cohere-transcribe-2.0-8bit");

    const calls: string[] = [];
    const dl = (id: string) => {
      calls.push(id);
      return Promise.resolve();
    };
    expect(maybeStartAlignerDownload({ download: dl })).toBe(false);
    expect(calls).toEqual([]);

    // Explicit Nano override over Qwen3 default voice still skips.
    setDefaultVoice("local-mlx", "local-mlx/qwen3-1.7b-8bit");
    writeSetting(
      "meeting_stt_model",
      JSON.stringify({
        provider: "local-mlx",
        model_id: "local-mlx/cohere-transcribe-2.0-nano-8bit",
        model_name: "Cohere Transcribe 2 Nano",
      }),
    );
    expect(maybeStartAlignerDownload({ download: dl })).toBe(false);
    expect(calls).toEqual([]);

    // Clearing the Cohere override falls back to Qwen3 and immediately downloads.
    deleteSetting("meeting_stt_model");
    expect(maybeStartAlignerDownload({ download: dl })).toBe(true);
    expect(calls).toEqual(["qwen3-forced-aligner-0.6b-8bit"]);
  });

  it("triggers aligner download immediately via routes when switching away from Cohere", async () => {
    getDb()
      .prepare(
        "INSERT INTO meetings (id, status, audio_dir, duration_ms) VALUES (?, 'recorded', ?, 1000)",
      )
      .run("cohere-route-switch", "/tmp");
    setDefaultVoice("local-mlx", "local-mlx/cohere-transcribe-2.0-8bit");
    const app = createApp();
    const calls: string[] = [];
    const dl = (id: string) => {
      calls.push(id);
      return Promise.resolve();
    };

    // Saving Cohere as meeting_stt_model keeps aligner un-downloaded.
    const setCohere = await app.request("/api/settings/meeting_stt_model", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        value: JSON.stringify({
          provider: "local-mlx",
          model_id: "local-mlx/cohere-transcribe-2.0-8bit",
          model_name: "Cohere Transcribe 2",
        }),
      }),
    });
    expect(setCohere.status).toBe(200);
    expect(maybeStartAlignerDownload({ download: dl })).toBe(false);

    // Switching meeting_stt_model to Qwen3 triggers the download inside the route.
    const setQwen = await app.request("/api/settings/meeting_stt_model", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        value: JSON.stringify({
          provider: "local-mlx",
          model_id: "local-mlx/qwen3-1.7b-8bit",
          model_name: "Qwen3 Pro",
        }),
      }),
    });
    expect(setQwen.status).toBe(200);
    // Once-flag is already flipped by the PUT route side-effect.
    expect(maybeStartAlignerDownload({ download: dl })).toBe(false);
    expect(calls).toEqual([]);

    // Same when switching default voice away from Cohere with "Same as dictation".
    _resetAlignerDownloadFlag();
    deleteSetting("meeting_stt_model");
    const switchVoice = await app.request("/api/models/configured", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        provider: "local-mlx",
        model_id: "local-mlx/qwen3-1.7b-8bit",
        model_name: "Qwen3 Pro",
        type: "voice",
        is_default: true,
      }),
    });
    expect(switchVoice.status).toBe(201);
    expect(maybeStartAlignerDownload({ download: dl })).toBe(false);
  });
});
