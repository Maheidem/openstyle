import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SETTINGS_KEYS } from "@openstyle/validations";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import createApp from "../src/index.js";
import { closeDb, getDb } from "../src/lib/db.js";
import type { CallProfile } from "../src/lib/llm/model-profiles.js";
import {
  DOSSIER_MAX_OUTPUT_TOKENS,
  dismissPersonDossierItem,
  generatePersonDossier,
  isPeopleDossierAutoEnabled,
  type PersonDossierDeps,
  type PersonDossierLlmOutput,
  readPersonDossier,
  savePersonDossierNotes,
} from "../src/lib/meetings/person-dossier.js";
import {
  encodeEmbedding,
  normalizeEmbedding,
} from "../src/lib/meetings/speaker-auto-id.js";

function unitVec(seed: number, dim = 256): Uint8Array {
  const arr = new Array<number>(dim).fill(0);
  arr[seed % dim] = 1;
  const norm = normalizeEmbedding(arr);
  if (!norm) throw new Error("failed to normalize");
  return encodeEmbedding(norm);
}

const FAKE_PROFILE = {
  provider: "local-mlx-llm",
  modelId: "sensenova-loop-9b-4bit",
  taskId: "meetingSummarize",
  maxOutputTokens: 2048,
} as unknown as CallProfile;

function makeFakeDeps(output: PersonDossierLlmOutput) {
  const callMock = vi.fn(async () => ({
    object: output,
    finishReason: "stop" as const,
    rawFinishReason: "stop",
    usage: { input: 100, output: 80, reasoning: 0, cached: 0 },
    modelRequested: "sensenova-loop-9b-4bit",
    modelServed: "sensenova-loop-9b-4bit",
    latencyMs: 50,
    queuedMs: 0,
    attempt: 1,
    paramsLedger: {} as never,
    structuredMode: "json_schema" as const,
    callId: null,
  }));
  const deps: PersonDossierDeps = {
    callStructured: callMock as unknown as PersonDossierDeps["callStructured"],
    resolveProfile: async () => FAKE_PROFILE,
    now: () => 1_700_000_000_000,
  };
  return { deps, callMock };
}

describe("person-dossier", () => {
  let tmpDir: string;
  let prevDbPath: string | undefined;

  beforeEach(() => {
    tmpDir = mkdtempSync(join(tmpdir(), "openstyle-dossier-"));
    prevDbPath = process.env.OPENSTYLE_DB_PATH;
    process.env.OPENSTYLE_DB_PATH = join(tmpDir, "test.db");
    closeDb();
  });

  afterEach(() => {
    closeDb();
    if (prevDbPath === undefined) delete process.env.OPENSTYLE_DB_PATH;
    else process.env.OPENSTYLE_DB_PATH = prevDbPath;
    rmSync(tmpDir, { recursive: true, force: true });
  });

  it("defaults people_dossier_auto_enabled to true unless explicitly false", () => {
    const db = getDb();
    expect(isPeopleDossierAutoEnabled(db)).toBe(true);
    db.prepare(`INSERT INTO settings (key, value) VALUES (?, ?)`).run(
      SETTINGS_KEYS.peopleDossierAutoEnabled,
      "false",
    );
    expect(isPeopleDossierAutoEnabled(db)).toBe(false);
  });

  it("enforces 2+ meetings for style, resolves citations, preserves user notes, and remembers dismissed items", async () => {
    const db = getDb();
    const now = Date.now();
    db.prepare(
      `INSERT INTO speaker_voiceprints
         (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at)
       VALUES (?, ?, ?, ?, 1, 60000, ?, ?)`,
    ).run("vp-1", "Marija", "marija", unitVec(3), now, now);

    db.prepare(
      `INSERT INTO meetings (id, title, status, started_at, duration_ms, created_at)
       VALUES (?, ?, 'summarized', ?, 60000, ?)`,
    ).run("m-1", "Atlas Pilot Kickoff", now - 2000, now);
    db.prepare(
      `INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, confirmed_at, updated_at)
       VALUES (?, 'Them 1', 'Marija', ?, ?)`,
    ).run("m-1", now, now);
    db.prepare(
      `INSERT INTO meeting_segments (meeting_id, idx, source, speaker_label, start_ms, end_ms, text)
       VALUES ('m-1', 0, 'system', 'Them 1', 0, 5000, 'I will prepare the pilot leadership memo by Friday.')`,
    ).run();

    // Save pinned user note first
    savePersonDossierNotes(db, "vp-1", "Prefers agenda 1 day ahead.");

    // 1 meeting only -> style must stay empty even if LLM returns one!
    const { deps, callMock } = makeFakeDeps({
      role_summary: "Leads pilot communication and stakeholder alignment.",
      expertise: [
        { text: "Pilot governance & executive comms", sources: ["M1"] },
        { text: "Uncited hallucination should be dropped", sources: [] },
      ],
      style: [{ text: "Very direct and concise", sources: ["M1"] }],
      open_loops_theirs: [
        { text: "Prepare pilot leadership memo by Friday", sources: ["M1"] },
      ],
      open_loops_yours: [
        { text: "Send Baton transcript to Marija", sources: ["M1"] },
      ],
    });

    const first = await generatePersonDossier(db, "vp-1", { deps });
    expect(first).not.toBeNull();
    expect(first?.roleSummary).toContain("stakeholder alignment");
    expect(first?.expertise).toHaveLength(1);
    expect(first?.expertise[0]?.citations).toEqual([
      { meetingId: "m-1", title: "Atlas Pilot Kickoff", startedAt: now - 2000 },
    ]);
    // Style blocked at 1 meeting
    expect(first?.style).toHaveLength(0);
    // User notes preserved
    expect(first?.userNotes).toBe("Prefers agenda 1 day ahead.");
    expect(callMock).toHaveBeenCalledTimes(1);
    expect(
      (callMock.mock.calls[0] as unknown as [{ maxOutputTokens: number }])[0]
        .maxOutputTokens,
    ).toBe(DOSSIER_MAX_OUTPUT_TOKENS);
    expect(DOSSIER_MAX_OUTPUT_TOKENS).toBeGreaterThanOrEqual(2048);

    // Calling again without force and unchanged input skips LLM
    await generatePersonDossier(db, "vp-1", { deps });
    expect(callMock).toHaveBeenCalledTimes(1);
    expect(
      (callMock.mock.calls[0] as unknown as [{ maxOutputTokens: number }])[0]
        .maxOutputTokens,
    ).toBe(DOSSIER_MAX_OUTPUT_TOKENS);
    expect(DOSSIER_MAX_OUTPUT_TOKENS).toBeGreaterThanOrEqual(2048);

    // Dismiss one open loop
    const loopId = first!.openLoopsTheirs[0]!.id;
    const afterDismiss = dismissPersonDossierItem(
      db,
      "vp-1",
      "openLoopsTheirs",
      loopId,
    );
    expect(afterDismiss?.openLoopsTheirs).toHaveLength(0);

    // Add a 2nd meeting -> now style unlocks, AND dismissed item stays gone!
    db.prepare(
      `INSERT INTO meetings (id, title, status, started_at, duration_ms, created_at)
       VALUES (?, ?, 'summarized', ?, 60000, ?)`,
    ).run("m-2", "Atlas Sync 2", now - 1000, now);
    db.prepare(
      `INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, confirmed_at, updated_at)
       VALUES (?, 'Them 1', 'Marija', ?, ?)`,
    ).run("m-2", now, now);

    const second = await generatePersonDossier(db, "vp-1", { deps });
    expect(callMock).toHaveBeenCalledTimes(2);
    expect(second?.style).toHaveLength(1);
    expect(second?.style[0]?.text).toBe("Very direct and concise");
    // Dismissed loop must NOT come back
    expect(second?.openLoopsTheirs).toHaveLength(0);
    // Pinned notes still intact
    expect(second?.userNotes).toBe("Prefers agenda 1 day ahead.");

    // Route integration: PATCH notes + GET detail includes dossier
    const app = createApp();
    const notesRes = await app.request("/api/voiceprints/vp-1/dossier/notes", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ userNotes: "Updated note" }),
    });
    expect(notesRes.status).toBe(200);
    const detRes = await app.request("/api/voiceprints/vp-1/detail");
    expect(detRes.status).toBe(200);
    const det = (await detRes.json()) as {
      dossier: { userNotes: string; style: unknown[] } | null;
    };
    expect(det.dossier?.userNotes).toBe("Updated note");
    expect(det.dossier?.style).toHaveLength(1);
    expect(readPersonDossier(db, "vp-1")?.userNotes).toBe("Updated note");

    // Inline edit a dossier item via POST /:id/dossier/edit
    const styleId = second!.style[0]!.id;
    const editRes = await app.request("/api/voiceprints/vp-1/dossier/edit", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        section: "style",
        itemId: styleId,
        text: "Direct, concise, prefers bullets",
      }),
    });
    expect(editRes.status).toBe(200);
    const edited = (await editRes.json()) as {
      dossier: { style: Array<{ id: string; text: string }> };
    };
    expect(edited.dossier.style[0]?.text).toBe(
      "Direct, concise, prefers bullets",
    );
  });
});
