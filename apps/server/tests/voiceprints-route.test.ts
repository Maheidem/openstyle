import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import createApp from "../src/index.js";
import { wavHeader } from "../src/lib/audio/wav.js";
import { closeDb, getDb } from "../src/lib/db.js";
import {
  encodeEmbedding,
  normalizeEmbedding,
} from "../src/lib/meetings/speaker-auto-id.js";

function unitVec(seed: number, dim = 256): Uint8Array {
  const arr = new Array<number>(dim).fill(0);
  arr[seed % dim] = 1;
  arr[(seed + 1) % dim] = 0.25;
  const norm = normalizeEmbedding(arr);
  if (!norm) throw new Error("failed to normalize test vector");
  return encodeEmbedding(norm);
}

function makeSilentWav(durationMs: number, sampleRate = 16_000): Buffer {
  const numSamples = Math.round((durationMs / 1000) * sampleRate);
  const pcm = Buffer.alloc(numSamples * 2);
  const header = wavHeader(
    { sampleRate, channels: 1, bitsPerSample: 16 },
    pcm.byteLength,
  );
  return Buffer.concat([Buffer.from(header), pcm]);
}

describe("/api/voiceprints", () => {
  let tmpDir: string;
  let prevDbPath: string | undefined;

  beforeEach(() => {
    tmpDir = mkdtempSync(join(tmpdir(), "openstyle-vp-route-"));
    prevDbPath = process.env.OPENSTYLE_DB_PATH;
    process.env.OPENSTYLE_DB_PATH = join(tmpDir, "test.db");
    closeDb();
  });

  afterEach(() => {
    closeDb();
    if (prevDbPath === undefined) {
      delete process.env.OPENSTYLE_DB_PATH;
    } else {
      process.env.OPENSTYLE_DB_PATH = prevDbPath;
    }
    rmSync(tmpDir, { recursive: true, force: true });
  });

  it("lists, renames, updates aliases, rejects conflicts, merges, and deletes voiceprints", async () => {
    const app = createApp();
    const db = getDb();
    const now = Date.now();
    const insert = db.prepare(
      `INSERT INTO speaker_voiceprints
         (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    );
    insert.run(
      "vp-1",
      "Alice",
      "alice",
      unitVec(1),
      2,
      45_000,
      now - 1000,
      now,
    );
    insert.run(
      "vp-2",
      "alice@example.com",
      "alice@example.com",
      unitVec(1),
      1,
      25_000,
      now - 500,
      now,
    );
    insert.run("vp-3", "Bob", "bob", unitVec(10), 1, 15_000, now, now);

    const listRes = await app.request("/api/voiceprints");
    expect(listRes.status).toBe(200);
    const listBody = (await listRes.json()) as {
      voiceprints: Array<{
        id: string;
        displayName: string;
        aliases: string[];
        sampleCount: number;
      }>;
    };
    expect(listBody.voiceprints).toHaveLength(3);

    // Rename vp-3 + update aliases
    const renameRes = await app.request("/api/voiceprints/vp-3", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        displayName: "Robert",
        aliases: ["bob@example.com", "Bob"],
      }),
    });
    expect(renameRes.status).toBe(200);
    const renameBody = (await renameRes.json()) as {
      voiceprint: { displayName: string; aliases: string[] };
    };
    expect(renameBody.voiceprint.displayName).toBe("Robert");
    expect(renameBody.voiceprint.aliases).toEqual(["bob@example.com", "Bob"]);

    // Rename collision -> 409
    const conflictRes = await app.request("/api/voiceprints/vp-1", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ displayName: "robert" }),
    });
    expect(conflictRes.status).toBe(409);

    // Merge vp-2 into vp-1 preserves source displayName as alias
    const mergeRes = await app.request("/api/voiceprints/merge", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ sourceId: "vp-2", targetId: "vp-1" }),
    });
    expect(mergeRes.status).toBe(200);
    const mergeBody = (await mergeRes.json()) as {
      voiceprint: {
        id: string;
        sampleCount: number;
        totalSpeechMs: number;
        aliases: string[];
      };
    };
    expect(mergeBody.voiceprint.id).toBe("vp-1");
    expect(mergeBody.voiceprint.sampleCount).toBe(3);
    expect(mergeBody.voiceprint.totalSpeechMs).toBe(70_000);
    expect(mergeBody.voiceprint.aliases).toEqual(["alice@example.com"]);

    // Delete single
    const delRes = await app.request("/api/voiceprints/vp-3", {
      method: "DELETE",
    });
    expect(delRes.status).toBe(200);

    // Clear all
    const clearRes = await app.request("/api/voiceprints", {
      method: "DELETE",
    });
    expect(clearRes.status).toBe(200);
    expect((await clearRes.json()) as { deleted: number }).toEqual({
      deleted: 1,
    });
  });

  it("returns People v2 overview, detail metrics, audio clips, duplicate pairs, recurring unknowns, and cluster assignment", async () => {
    const app = createApp();
    const db = getDb();
    const now = Date.now();

    const audioDir = join(tmpDir, "meeting-1-audio");
    const { mkdirSync } = await import("node:fs");
    mkdirSync(audioDir, { recursive: true });
    writeFileSync(join(audioDir, "system.wav"), makeSilentWav(12_000));

    // Folder + 3 meetings
    db.prepare(
      `INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)`,
    ).run("f-1", "Atlas", now, now);

    const insMeeting = db.prepare(
      `INSERT INTO meetings (id, title, status, started_at, duration_ms, audio_dir, folder_id, created_at)
       VALUES (?, ?, 'summarized', ?, ?, ?, ?, ?)`,
    );
    insMeeting.run(
      "m-1",
      "Atlas Sync 1",
      now - 3000,
      60_000,
      audioDir,
      "f-1",
      now,
    );
    insMeeting.run("m-2", "Atlas Sync 2", now - 2000, 60_000, null, "f-1", now);
    insMeeting.run(
      "m-3",
      "Unindexed Old",
      now - 1000,
      60_000,
      audioDir,
      "f-1",
      now,
    );

    // Segments for m-1
    const insSeg = db.prepare(
      `INSERT INTO meeting_segments (meeting_id, idx, source, speaker_label, start_ms, end_ms, text)
       VALUES (?, ?, ?, ?, ?, ?, ?)`,
    );
    insSeg.run(
      "m-1",
      0,
      "system",
      "Them 1",
      1000,
      7000,
      "Hello everyone from Marija here",
    );
    insSeg.run("m-1", 1, "mic", "Me", 7000, 11000, "Thanks Marija");

    // Voiceprints: Marija + near-duplicate email voiceprint
    const insVp = db.prepare(
      `INSERT INTO speaker_voiceprints
         (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    );
    insVp.run("vp-m1", "Marija", "marija", unitVec(5), 2, 200_000, now, now);
    insVp.run(
      "vp-m2",
      "marija@symphony.is",
      "marija@symphony.is",
      unitVec(5),
      1,
      40_000,
      now - 100,
      now,
    );

    // Confirmed speaker in m-1, pending suggestion in m-2
    db.prepare(
      `INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, confirmed_at, updated_at)
       VALUES (?, ?, ?, ?, ?)`,
    ).run("m-1", "Them 1", "Marija", now, now);
    db.prepare(
      `INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, auto_source, auto_confidence, updated_at)
       VALUES (?, ?, ?, 'voiceprint', 0.64, ?)`,
    ).run("m-2", "Them 1", "Marija", now);

    // Recurring unknown voice in m-1 (Them 2) and m-2 (Them 2) with identical embedding
    const insEmb = db.prepare(
      `INSERT INTO meeting_speaker_embeddings (meeting_id, speaker_label, embedding, speech_ms, created_at)
       VALUES (?, ?, ?, ?, ?)`,
    );
    insEmb.run("m-1", "Them 2", unitVec(42), 18_000, now);
    insEmb.run("m-2", "Them 2", unitVec(42), 22_000, now);

    // 1. Overview
    const ovRes = await app.request("/api/voiceprints/overview");
    expect(ovRes.status).toBe(200);
    const ov = (await ovRes.json()) as {
      voiceprints: Array<{
        id: string;
        strength: string;
        folderNames: string[];
        hasAudioSample: boolean;
      }>;
      similarPairs: Array<{ kind: string; similarity: number }>;
      pendingSuggestions: Array<{ meetingId: string; suggestedName: string }>;
      recurringUnknowns: Array<{
        meetingCount: number;
        appearances: Array<{ meetingId: string; speakerLabel: string }>;
      }>;
      unindexedMeetingCount: number;
    };
    const marija = ov.voiceprints.find((v) => v.id === "vp-m1");
    expect(marija?.strength).toBe("strong");
    expect(marija?.folderNames).toEqual(["Atlas"]);
    expect(marija?.hasAudioSample).toBe(true);
    expect(ov.similarPairs).toHaveLength(1);
    expect(ov.similarPairs[0]?.kind).toBe("likely_duplicate");
    expect(ov.pendingSuggestions).toHaveLength(1);
    expect(ov.pendingSuggestions[0]?.suggestedName).toBe("Marija");
    expect(ov.recurringUnknowns).toHaveLength(1);
    expect(ov.recurringUnknowns[0]?.meetingCount).toBe(2);
    expect(ov.unindexedMeetingCount).toBe(1); // m-3 has audioDir and no embeddings

    // 2. Detail
    const detRes = await app.request("/api/voiceprints/vp-m1/detail");
    expect(detRes.status).toBe(200);
    const det = (await detRes.json()) as {
      confirmedCount: number;
      suggestedCount: number;
      avgSharePct: number | null;
      meetings: Array<{ id: string; status: string }>;
      similarPeople: Array<{ id: string }>;
    };
    expect(det.confirmedCount).toBe(1);
    expect(det.suggestedCount).toBe(1);
    expect(det.avgSharePct).toBe(60); // 6s / (6s + 4s) = 60%
    expect(det.meetings).toHaveLength(2);
    expect(det.similarPeople).toHaveLength(1);

    // 3. Audio clip slicing (both voiceprint endpoint and speaker endpoint)
    const audioRes = await app.request("/api/voiceprints/vp-m1/audio");
    expect(audioRes.status).toBe(200);
    expect(audioRes.headers.get("content-type")).toBe("audio/wav");
    const wavBytes = new Uint8Array(await audioRes.arrayBuffer());
    expect(wavBytes.byteLength).toBeGreaterThan(44);
    expect(String.fromCharCode(...wavBytes.slice(0, 4))).toBe("RIFF");

    const spkAudioRes = await app.request(
      "/api/voiceprints/speaker-audio/m-1/Them%201",
    );
    expect(spkAudioRes.status).toBe(200);

    // 4. Assign recurring unknown cluster -> confirms both meetings & enrolls voiceprint
    const assignRes = await app.request("/api/voiceprints/assign-cluster", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        displayName: "Vukasin",
        appearances: ov.recurringUnknowns[0]!.appearances.map((a) => ({
          meetingId: a.meetingId,
          speakerLabel: a.speakerLabel,
        })),
      }),
    });
    expect(assignRes.status).toBe(200);
    const assignBody = (await assignRes.json()) as {
      updatedCount: number;
      enrolledCount: number;
    };
    expect(assignBody.updatedCount).toBe(2);
    expect(assignBody.enrolledCount).toBe(2);

    // 5. Confirm pending suggestion
    const confRes = await app.request("/api/voiceprints/confirm-speaker", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        meetingId: "m-2",
        speakerLabel: "Them 1",
        displayName: "Marija",
      }),
    });
    expect(confRes.status).toBe(200);

    // Overview should now have 0 pending suggestions and 0 recurring unknowns
    const ovAfter = (await (
      await app.request("/api/voiceprints/overview")
    ).json()) as {
      voiceprints: Array<{ id: string; isOwner: boolean }>;
      similarPairs: unknown[];
      pendingSuggestions: unknown[];
      recurringUnknowns: unknown[];
    };
    expect(ovAfter.pendingSuggestions).toHaveLength(0);
    expect(ovAfter.recurringUnknowns).toHaveLength(0);
    expect(ovAfter.similarPairs).toHaveLength(1);

    // 6. Dismiss duplicate pair -> disappears from overview
    const dismissDupRes = await app.request(
      "/api/voiceprints/dismiss-duplicate",
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ aId: "vp-m1", bId: "vp-m2" }),
      },
    );
    expect(dismissDupRes.status).toBe(200);

    // 7. Mark vp-m2 as owner ("Me") -> pinned first in overview
    const ownerRes = await app.request("/api/voiceprints/vp-m2/set-owner", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ isOwner: true }),
    });
    expect(ownerRes.status).toBe(200);

    const ovFinal = (await (
      await app.request("/api/voiceprints/overview")
    ).json()) as {
      voiceprints: Array<{ id: string; isOwner: boolean }>;
      similarPairs: unknown[];
    };
    expect(ovFinal.similarPairs).toHaveLength(0);
    expect(ovFinal.voiceprints[0]?.id).toBe("vp-m2");
    expect(ovFinal.voiceprints[0]?.isOwner).toBe(true);
  });
});
