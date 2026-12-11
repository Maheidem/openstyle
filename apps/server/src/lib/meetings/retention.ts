import { unlinkSync } from "node:fs";
import { join } from "node:path";
import {
  MIC_WAV,
  parseMeetingRetentionDays,
  SETTINGS_KEYS,
  SYSTEM_ORIGINAL_WAV,
  SYSTEM_REPAIR_TMP,
  SYSTEM_WAV,
} from "@openstyle/validations";
import { createDailySweep } from "../daily-sweep.js";
import { getDb, readSetting } from "../db.js";

/**
 * Meeting audio retention: the WAV files are the heavy part of a meeting
 * (transcripts and summaries are a few KB of DB rows), so the sweep deletes
 * only mic.wav/system.wav (and system.original.wav, kept by an issue #170
 * track repair, and the temp file of a repair that stopped half way) once a
 * meeting is older than `meeting_retention_days` and nulls `audio_dir` as
 * the "audio is gone" marker. DB rows (segments + summaries) are kept forever.
 * A meeting with retention_exempt = 1 (eval gold meetings) is never swept.
 *
 * Uses the same daily sweep as lib/history-store.ts.
 */

export const MEETING_RETENTION_SETTING_KEY = SETTINGS_KEYS.meetingRetentionDays;

interface ExpiredMeetingRow {
  id: string;
  audio_dir: string;
}

/**
 * Delete the audio files of every expired meeting and null its audio_dir.
 * Meetings still 'recording' and exempt meetings are never touched. Returns the number of
 * meetings whose audio was purged.
 */
export function purgeExpiredMeetingAudio(): number {
  const days = parseMeetingRetentionDays(
    readSetting(MEETING_RETENTION_SETTING_KEY),
  );
  if (days === null) return 0;
  const cutoff = Date.now() - days * 24 * 60 * 60 * 1000;

  const db = getDb();
  const rows = db
    .prepare(
      `SELECT id, audio_dir FROM meetings
       WHERE status != 'recording'
         AND retention_exempt = 0
         AND audio_dir IS NOT NULL
         AND created_at < ?`,
    )
    .all(cutoff) as unknown as ExpiredMeetingRow[];

  let purged = 0;
  for (const row of rows) {
    // SYSTEM_ORIGINAL_WAV exists only after an issue #170 track repair.
    // SYSTEM_REPAIR_TMP exists only after a repair that stopped half way.
    for (const name of [
      MIC_WAV,
      SYSTEM_WAV,
      SYSTEM_ORIGINAL_WAV,
      SYSTEM_REPAIR_TMP,
    ]) {
      try {
        unlinkSync(join(row.audio_dir, name));
      } catch {
        // Already gone (or the dir was removed manually) — still mark it.
      }
    }
    db.prepare("UPDATE meetings SET audio_dir = NULL WHERE id = ?").run(row.id);
    purged++;
  }
  return purged;
}

const meetingSweep = createDailySweep(() => {
  purgeExpiredMeetingAudio();
});

export const startMeetingRetentionSweep = meetingSweep.start;
export const stopMeetingRetentionSweep = meetingSweep.stop;
