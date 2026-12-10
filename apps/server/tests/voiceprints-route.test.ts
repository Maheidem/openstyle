import { afterEach, beforeEach, describe, expect, it } from "vitest";
import createApp from "../src/index.js";
import { getDb } from "../src/lib/db.js";
import {
  encodeEmbedding,
  normalizeEmbedding,
} from "../src/lib/meetings/speaker-auto-id.js";

function seedVoiceprint(
  id: string,
  displayName: string,
  vec: number[],
  sampleCount = 1,
  totalSpeechMs = 15_000,
): void {
  const norm = normalizeEmbedding(vec);
  if (!norm) throw new Error("invalid vec");
  const now = Date.now();
  getDb()
    .prepare(
      `INSERT INTO speaker_voiceprints
         (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    )
    .run(
      id,
      displayName,
      displayName.trim().toLowerCase(),
      encodeEmbedding(norm),
      sampleCount,
      totalSpeechMs,
      now,
      now,
    );
}

describe("/api/voiceprints", () => {
  const app = createApp();

  beforeEach(() => {
    getDb().prepare("DELETE FROM speaker_voiceprints").run();
  });

  afterEach(() => {
    getDb().prepare("DELETE FROM speaker_voiceprints").run();
  });

  it("lists, renames, rejects conflicts, merges, and deletes voiceprints", async () => {
    seedVoiceprint("vp-1", "Ana", [1, 0, 0, 0], 2, 30_000);
    seedVoiceprint("vp-2", "Ana Souza", [0.9, 0.1, 0, 0], 1, 10_000);
    seedVoiceprint("vp-3", "Lucas", [0, 1, 0, 0], 1, 20_000);

    // GET list
    const listRes = await app.request("/api/voiceprints");
    expect(listRes.status).toBe(200);
    const listBody = (await listRes.json()) as {
      voiceprints: Array<{
        id: string;
        displayName: string;
        sampleCount: number;
      }>;
    };
    expect(listBody.voiceprints).toHaveLength(3);

    // PATCH rename
    const renameRes = await app.request("/api/voiceprints/vp-3", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ displayName: "Lucas Silva" }),
    });
    expect(renameRes.status).toBe(200);
    const renameBody = (await renameRes.json()) as {
      voiceprint: { displayName: string };
    };
    expect(renameBody.voiceprint.displayName).toBe("Lucas Silva");

    // PATCH conflict -> 409
    const conflictRes = await app.request("/api/voiceprints/vp-1", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ displayName: "ana souza" }),
    });
    expect(conflictRes.status).toBe(409);

    // POST merge vp-1 into vp-2
    const mergeRes = await app.request("/api/voiceprints/merge", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ sourceId: "vp-1", targetId: "vp-2" }),
    });
    expect(mergeRes.status).toBe(200);
    const mergeBody = (await mergeRes.json()) as {
      voiceprint: { id: string; sampleCount: number; totalSpeechMs: number };
    };
    expect(mergeBody.voiceprint.id).toBe("vp-2");
    expect(mergeBody.voiceprint.sampleCount).toBe(3);
    expect(mergeBody.voiceprint.totalSpeechMs).toBe(40_000);

    // DELETE single
    const delRes = await app.request("/api/voiceprints/vp-3", {
      method: "DELETE",
    });
    expect(delRes.status).toBe(200);

    // DELETE clear all
    const clearRes = await app.request("/api/voiceprints", {
      method: "DELETE",
    });
    expect(clearRes.status).toBe(200);
    expect(await clearRes.json()).toEqual({ deleted: 1 });
  });
});
