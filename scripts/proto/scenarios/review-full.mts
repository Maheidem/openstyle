// Full review scenario for `pnpm review:web`: builds on `demo` (meetings,
// folders, tags, summaries, Ask threads, dictation history, vocabulary) and
// adds enabled feature flags + fictional People voiceprints and dossiers so
// every single route renders populated, realistic data.
import { seedDemo } from "../lib/demo-seed.mjs";
import { upsertSetting, withDb } from "./common.mts";

function fakeEmbedding(seedNum: number): Uint8Array {
  const arr = new Float32Array(256);
  for (let i = 0; i < arr.length; i++) {
    arr[i] = Math.sin((i + 1) * (seedNum + 1) * 0.13);
  }
  return new Uint8Array(arr.buffer);
}

export function seed(dbPath: string): void {
  seedDemo(dbPath);
  withDb(dbPath, (db) => {
    upsertSetting(db, "meeting_chat_enabled", "true");
    upsertSetting(db, "llm_cleanup", "true");
    upsertSetting(db, "meeting_calendar_enabled", "true");
    upsertSetting(db, "advanced_mode", "true");

    const now = Date.now();
    const insertVp = db.prepare(
      `INSERT OR IGNORE INTO speaker_voiceprints
         (id, display_name, name_norm, embedding, sample_count, total_speech_ms,
          updated_at, created_at, aliases_json, is_owner)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    );
    insertVp.run(
      "vp_owner_demo",
      "Alex Rivera",
      "alex rivera",
      fakeEmbedding(1),
      14,
      980_000,
      now,
      now - 20 * 86_400_000,
      JSON.stringify(["Alex", "Me"]),
      1,
    );
    insertVp.run(
      "vp_ana_demo",
      "Ana Ribeiro",
      "ana ribeiro",
      fakeEmbedding(2),
      9,
      620_000,
      now,
      now - 14 * 86_400_000,
      JSON.stringify(["Ana UX"]),
      0,
    );
    insertVp.run(
      "vp_carlos_demo",
      "Carlos Mendes",
      "carlos mendes",
      fakeEmbedding(3),
      4,
      210_000,
      now,
      now - 7 * 86_400_000,
      JSON.stringify(["Carlos"]),
      0,
    );

    const insertDossier = db.prepare(
      `INSERT OR IGNORE INTO person_dossiers
         (voiceprint_id, input_hash, role_summary, expertise_json, style_json,
          open_loops_theirs_json, open_loops_yours_json, user_notes,
          dismissed_keys_json, meeting_count_processed, generated_at, updated_at)
       VALUES (?, 'demo-hash', ?, ?, ?, ?, ?, ?, '[]', ?, ?, ?)`,
    );
    insertDossier.run(
      "vp_ana_demo",
      "Product & UX Design Lead reviewing the Openstyle Design System v1.0 rollout.",
      JSON.stringify([
        "Design systems",
        "Typography & accessibility",
        "Editorial calm UI",
      ]),
      JSON.stringify([
        "Direct feedback with concrete visual examples",
        "Checks both Light and Dark mode contrast",
      ]),
      JSON.stringify([
        {
          text: "Review desktop component spacing and Meetings header hierarchy",
          meetingId: "meet_extra_1",
        },
      ]),
      JSON.stringify([
        {
          text: "Share tokenized LAN link for live browser review",
          meetingId: "meet_extra_0",
        },
      ]),
      "Prefers flat hairline cards on collection screens and open editorial prose on transcript detail.",
      6,
      now - 3_600_000,
      now,
    );
    insertDossier.run(
      "vp_carlos_demo",
      "Audio & Speech Systems Engineer focused on Core ML and diarization quality.",
      JSON.stringify([
        "Core ML ASR",
        "Speaker diarization",
        "Voiceprint hygiene",
      ]),
      JSON.stringify(["Metric-driven, validates with real audio benchmarks"]),
      JSON.stringify([]),
      JSON.stringify([]),
      "",
      4,
      now - 7_200_000,
      now,
    );
  });
}
