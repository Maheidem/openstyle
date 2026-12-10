/**
 * Background library scan for People v2:
 * 1. Indexes older meetings that still have system.wav on disk but no rows in
 *    `meeting_speaker_embeddings` (using `fluidaudio-diarize --with-embeddings`
 *    without touching transcripts or confirmed speaker names).
 * 2. Enrolls voiceprints from confirmed speakers whose embeddings have not
 *    been enrolled yet (`enrolled_at IS NULL`).
 * 3. Runs cross-meeting auto speaker ID across all meetings with unnamed
 *    `Them *` speakers.
 */

import { existsSync } from "node:fs";
import { join } from "node:path";
import { createAppLogger } from "@openstyle/utils";
import { getDb } from "../db.js";
import {
  type DiarizeDeps,
  persistClusterEmbeddings,
  runDiarizerWithEmbeddings,
} from "./diarize.js";
import { matchAllUnnamedMeetings } from "./people-insights.js";
import {
  enrollSpeakerVoiceprint,
  MIN_ENROLL_SPEECH_MS,
} from "./speaker-auto-id.js";

const log = createAppLogger("library-scan");
const SYSTEM_WAV = "system.wav";

export interface LibraryScanStatus {
  status: "idle" | "running" | "done" | "cancelled" | "error";
  phase: "indexing" | "enrolling" | "matching" | null;
  totalMeetings: number;
  processedMeetings: number;
  currentMeetingTitle: string | null;
  indexedMeetings: number;
  enrolledVoiceprints: number;
  autoMatchedSpeakers: number;
  suggestedSpeakers: number;
  error: string | null;
  startedAt: number | null;
  finishedAt: number | null;
}

const state: LibraryScanStatus = {
  status: "idle",
  phase: null,
  totalMeetings: 0,
  processedMeetings: 0,
  currentMeetingTitle: null,
  indexedMeetings: 0,
  enrolledVoiceprints: 0,
  autoMatchedSpeakers: 0,
  suggestedSpeakers: 0,
  error: null,
  startedAt: null,
  finishedAt: null,
};

let cancelRequested = false;

export function getLibraryScanStatus(): LibraryScanStatus {
  return { ...state };
}

export function cancelLibraryScan(): LibraryScanStatus {
  if (state.status === "running") {
    cancelRequested = true;
  }
  return { ...state };
}

async function runScanJob(deps?: DiarizeDeps): Promise<void> {
  const db = getDb();
  try {
    // Phase 1: Index meetings missing embeddings whose system.wav is on disk.
    state.phase = "indexing";
    const candidates = (
      db
        .prepare(
          `SELECT m.id, m.title, m.audio_dir, COALESCE(m.duration_ms, 0) AS duration_ms
           FROM meetings m
           WHERE m.status IN ('transcribed', 'enhanced', 'summarized')
             AND m.audio_dir IS NOT NULL
             AND NOT EXISTS (
               SELECT 1 FROM meeting_speaker_embeddings e WHERE e.meeting_id = m.id
             )
           ORDER BY m.started_at DESC`,
        )
        .all() as unknown as {
        id: string;
        title: string | null;
        audio_dir: string | null;
        duration_ms: number;
      }[]
    ).filter((m) => m.audio_dir && existsSync(join(m.audio_dir, SYSTEM_WAV)));

    state.totalMeetings = candidates.length;
    state.processedMeetings = 0;

    for (const m of candidates) {
      if (cancelRequested) {
        state.status = "cancelled";
        state.phase = null;
        state.currentMeetingTitle = null;
        state.finishedAt = Date.now();
        return;
      }
      state.currentMeetingTitle = m.title || "Untitled meeting";
      try {
        const out = await runDiarizerWithEmbeddings(
          m.audio_dir!,
          m.duration_ms,
          deps,
        );
        if (out && Object.keys(out.embeddings).length > 0) {
          persistClusterEmbeddings(m.id, out.segments, out.embeddings);
          state.indexedMeetings += 1;
        }
      } catch (err) {
        log.warn(`library-scan: meeting ${m.id} failed: ${String(err)}`);
      }
      state.processedMeetings += 1;
    }

    if (cancelRequested) {
      state.status = "cancelled";
      state.phase = null;
      state.currentMeetingTitle = null;
      state.finishedAt = Date.now();
      return;
    }

    // Phase 2: Enroll voiceprints from confirmed speakers not yet enrolled.
    state.phase = "enrolling";
    state.currentMeetingTitle = null;
    const confirmedToEnroll = db
      .prepare(
        `SELECT e.meeting_id, e.speaker_label, ms.display_name
         FROM meeting_speaker_embeddings e
         JOIN meeting_speakers ms
           ON ms.meeting_id = e.meeting_id AND ms.speaker_label = e.speaker_label
         WHERE e.enrolled_at IS NULL
           AND e.speech_ms >= ?
           AND ms.confirmed_at IS NOT NULL
           AND ms.display_name IS NOT NULL
           AND TRIM(ms.display_name) != ''`,
      )
      .all(MIN_ENROLL_SPEECH_MS) as unknown as {
      meeting_id: string;
      speaker_label: string;
      display_name: string;
    }[];

    for (const row of confirmedToEnroll) {
      if (cancelRequested) break;
      const ok = enrollSpeakerVoiceprint(
        db,
        row.meeting_id,
        row.speaker_label,
        row.display_name,
      );
      if (ok) state.enrolledVoiceprints += 1;
    }

    // Phase 3: Match all unnamed speakers across indexed meetings.
    state.phase = "matching";
    const matched = matchAllUnnamedMeetings(db);
    state.autoMatchedSpeakers = matched.autoAppliedCount;
    state.suggestedSpeakers = matched.suggestedCount;

    state.status = cancelRequested ? "cancelled" : "done";
    state.phase = null;
    state.currentMeetingTitle = null;
    state.finishedAt = Date.now();
    log.info(
      `library-scan finished: status=${state.status} indexed=${state.indexedMeetings} enrolled=${state.enrolledVoiceprints} auto=${state.autoMatchedSpeakers} suggested=${state.suggestedSpeakers}`,
    );
  } catch (err) {
    state.status = "error";
    state.phase = null;
    state.currentMeetingTitle = null;
    state.error = err instanceof Error ? err.message : String(err);
    state.finishedAt = Date.now();
    log.warn(`library-scan error: ${state.error}`);
  }
}

export function startLibraryScan(deps?: DiarizeDeps): LibraryScanStatus {
  if (state.status === "running") {
    return { ...state };
  }
  cancelRequested = false;
  state.status = "running";
  state.phase = "indexing";
  state.totalMeetings = 0;
  state.processedMeetings = 0;
  state.currentMeetingTitle = null;
  state.indexedMeetings = 0;
  state.enrolledVoiceprints = 0;
  state.autoMatchedSpeakers = 0;
  state.suggestedSpeakers = 0;
  state.error = null;
  state.startedAt = Date.now();
  state.finishedAt = null;

  void runScanJob(deps);
  return { ...state };
}
