import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import createApp from "../src/index.js";
import { wavHeader } from "../src/lib/audio/wav.js";
import { closeDb, getDb } from "../src/lib/db.js";

function makeSilentWav(durationMs: number, sampleRate = 16_000): Buffer {
  const numSamples = Math.round((durationMs / 1000) * sampleRate);
  const pcm = Buffer.alloc(numSamples * 2);
  const header = wavHeader(
    { sampleRate, channels: 1, bitsPerSample: 16 },
    pcm.byteLength,
  );
  return Buffer.concat([Buffer.from(header), pcm]);
}

describe("GET /api/meetings/:id/audio-clip", () => {
  let tmpDir: string;
  let prevDbPath: string | undefined;

  beforeEach(() => {
    tmpDir = mkdtempSync(join(tmpdir(), "openstyle-audio-clip-"));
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

  it("slices a valid WAV clip, falls back across channels, and validates query params", async () => {
    const audioDir = join(tmpDir, "m-clip");
    mkdirSync(audioDir, { recursive: true });
    writeFileSync(join(audioDir, "system.wav"), makeSilentWav(5_000));

    const app = createApp();
    const db = getDb();
    const now = Date.now();
    db.prepare(
      `INSERT INTO meetings (id, title, status, started_at, duration_ms, audio_dir, created_at)
       VALUES ('m-clip', 'Clip Test', 'transcribed', ?, 5000, ?, ?)`,
    ).run(now, audioDir, now);

    // Valid system clip
    const okRes = await app.request(
      "/api/meetings/m-clip/audio-clip?startMs=1000&endMs=2500&source=system",
    );
    expect(okRes.status).toBe(200);
    expect(okRes.headers.get("content-type")).toBe("audio/wav");
    const wavBytes = new Uint8Array(await okRes.arrayBuffer());
    expect(wavBytes.byteLength).toBeGreaterThan(44);
    expect(Buffer.from(wavBytes.slice(0, 4)).toString("ascii")).toBe("RIFF");

    // Missing mic.wav falls back cleanly to system.wav
    const fallbackRes = await app.request(
      "/api/meetings/m-clip/audio-clip?startMs=500&endMs=1500&source=mic",
    );
    expect(fallbackRes.status).toBe(200);

    // Invalid params -> 400
    const badStart = await app.request(
      "/api/meetings/m-clip/audio-clip?startMs=-5&endMs=1000",
    );
    expect(badStart.status).toBe(400);

    const badRange = await app.request(
      "/api/meetings/m-clip/audio-clip?startMs=2000&endMs=1000",
    );
    expect(badRange.status).toBe(400);

    // Missing meeting -> 404
    const missing = await app.request(
      "/api/meetings/no-such-id/audio-clip?startMs=0&endMs=1000",
    );
    expect(missing.status).toBe(404);
  });
});
