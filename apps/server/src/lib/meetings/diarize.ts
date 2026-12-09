/**
 * Meeting diarization Phase 1 (specs/meeting-diarization.md).
 *
 * Opt-in, system-channel-only speaker labeling: after transcription
 * completes, `runDiarizationPass` spawns the `fluidaudio-diarize` native
 * helper against the meeting's raw `system.wav`, matches its output against
 * the meeting's already-persisted `meeting_segments` rows by timestamp
 * overlap (`assignSpeakerLabels`, spec §7), and writes the result as a
 * `speaker_label` column value ("1", "2", ... or NULL).
 *
 * Every failure mode here degrades silently to today's behavior (NULL label
 * → renders "Them") — this module never throws past `runDiarizationPass` in
 * normal operation; `assignSpeakerLabels` is the one pure, exception-free
 * piece, kept free of any `getDb()` call so it's importable and testable
 * without a database (mirrors why `merge.ts` is pure).
 *
 * Model bundling (amended 2026-08-25): the ~22MB offline model set ships
 * pre-bundled inside the app (`resources/models/speaker-diarization/`,
 * fetched at build time by `compile-native.js`) instead of being downloaded
 * on first opt-in. `getFluidAudioModelsDirPath` resolves the bundle the same
 * way `getFluidAudioDiarizeBinaryPath` resolves the binary, and every helper
 * invocation gets `--models-dir <dir>`. There is no download orchestration
 * left in this module — a missing bundle is a build/packaging gap, not a
 * user-triggerable action.
 */

import { execFile as execFileCb } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { promisify } from "node:util";
import { createAppLogger } from "@openstyle/utils";
import { SYSTEM_WAV } from "@openstyle/validations";
import { getDb, withTransaction } from "../db.js";
import {
  isDictationActive,
  waitForDictationIdle,
} from "../dictation-activity.js";
import {
  normalizeEmbedding,
  runAutoSpeakerId,
  saveMeetingSpeakerEmbeddings,
} from "./speaker-auto-id.js";

const log = createAppLogger("meeting-diarize");

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/**
 * Flat settings flag for meeting diarization (spec §8). DECISION 6
 * (specs/meeting-transcription-v2.md, owner 2026-10-06): diarization is ON
 * BY DEFAULT — only an explicit `"false"` row turns it off; a missing row
 * means on (the proof runs met both conditions of spec 4.3: D at most 10
 * percent of the audio length, no failure in 3 runs). The settings UI
 * derives its switch state from this rule via GET /diarization/status, so
 * the popover and the job can never disagree about the default.
 */
export function getMeetingDiarizationEnabledSetting(): boolean {
  const row = getDb()
    .prepare(
      "SELECT value FROM settings WHERE key = 'meeting_diarization_enabled'",
    )
    .get() as { value: string } | undefined;
  return row?.value !== "false";
}

// ---------------------------------------------------------------------------
// Binary path resolution
//
// Not `getNativeBinaryPath` (apps/electron/src/main/native-binary.ts) — that
// resolver imports `electron` and reads `app.isPackaged`, Electron-main-only
// code that apps/server cannot import.
//
// Deliberately NOT a `resourcesPath ? packaged : dev` either/or branch (the
// bug this replaced, and the same latent bug in whisper's
// `getResourcesDir()` in apps/server/src/lib/whisper/constants.ts):
// `process.resourcesPath` is *always* defined in Electron's main process —
// packaged or not — because it points at the Electron framework's own
// bundled `Resources/` dir (locale files, `default_app.asar`), not the app's.
// Branching on its truthiness therefore always takes the "packaged" branch in
// `npm run dev`, even though the real dev-mode assets sit at a
// `process.cwd()`-relative path instead. Follows the candidate-list pattern
// `mlxAsrWorkerCandidates()` (apps/server/src/lib/mlx-asr/python.ts) already
// gets right: build every path this could plausibly be at, and return the
// first one that actually exists on disk, instead of guessing which context
// we're in from a signal that doesn't distinguish them.
// ---------------------------------------------------------------------------

function fluidAudioBinaryCandidates(): string[] {
  const proc = process as NodeJS.Process & { resourcesPath?: string };
  const candidates: string[] = [];
  if (proc.resourcesPath) {
    candidates.push(join(proc.resourcesPath, "bin", "fluidaudio-diarize"));
  }
  candidates.push(
    join(
      process.cwd(),
      "resources",
      "bin",
      `${process.platform}-${process.arch}`,
      "fluidaudio-diarize",
    ),
  );
  return candidates;
}

export function getFluidAudioDiarizeBinaryPath(): string | null {
  return fluidAudioBinaryCandidates().find(existsSync) ?? null;
}

/**
 * Pre-bundled offline diarization models (spec §4, amended 2026-08-25 — the
 * models ship inside the app instead of being downloaded on first opt-in).
 * Same resolution precedent as `getFluidAudioDiarizeBinaryPath` above (see
 * that function's comment for why this is a candidate list, not a
 * `resourcesPath ? packaged : dev` branch): not platform/arch-scoped like
 * `resources/bin/${platform}-${arch}` — the ~22MB .mlmodelc set is the same
 * regardless of host arch, and diarization is macOS-only already, so there's
 * nothing to key this directory on (electron-builder.yml ships it under
 * mac's `extraResources` as `models`).
 *
 * Returns the directory to pass as `--models-dir` — the parent of
 * `speaker-diarization/`, not that subfolder itself; `fluidaudio-diarize`
 * resolves the `speaker-diarization/` layer internally
 * (`OfflineDiarizerModels.load(from:)`). Null when the bundle is missing
 * (a build/packaging gap — compile-native.js failed to fetch it, or this is
 * a checkout that never ran `npm run compile:native`).
 */
export function fluidAudioModelsDirCandidates(): string[] {
  const proc = process as NodeJS.Process & { resourcesPath?: string };
  const candidates: string[] = [];
  if (proc.resourcesPath) {
    candidates.push(join(proc.resourcesPath, "models"));
  }
  candidates.push(join(process.cwd(), "resources", "models"));
  return candidates;
}

export function getFluidAudioModelsDirPath(): string | null {
  return (
    fluidAudioModelsDirCandidates().find((dir) =>
      existsSync(join(dir, "speaker-diarization")),
    ) ?? null
  );
}

// ---------------------------------------------------------------------------
// Label assignment (spec §7) — pure, no I/O.
// ---------------------------------------------------------------------------

/** A system-channel `meeting_segments` row, raw/undrifted timestamps. */
export interface WhisperSegmentForDiarization {
  id: string;
  startMs: number;
  endMs: number;
}

/** One entry of the diarizer helper's JSON stdout (spec §4). */
export interface DiarizerSegment {
  speakerId: string;
  startTimeSeconds: number;
  endTimeSeconds: number;
  qualityScore?: number;
}

/** The `speaker_label` value to persist for one `meeting_segments` row. */
export interface SpeakerLabelAssignment {
  id: string;
  speakerLabel: string | null;
}

/**
 * Validate and order the diarizer's raw turns (specs/meeting-transcription-
 * v2.md §3.4): the cut rule and the label assignment both assume finite,\n * increasing turns in time order. Drop entries whose speakerId, start or
 * end is not a usable finite number, and turns with end <= start; sort the
 * rest by start. Returns null when nothing survives — the caller then
 * treats the pass as failed, exactly like malformed JSON.
 */
export function sanitizeDiarizerTurns(
  parsed: unknown[],
): DiarizerSegment[] | null {
  const usable = parsed.filter((t): t is DiarizerSegment => {
    if (typeof t !== "object" || t === null) return false;
    const d = t as DiarizerSegment;
    return (
      typeof d.speakerId === "string" &&
      d.speakerId.length > 0 &&
      typeof d.startTimeSeconds === "number" &&
      Number.isFinite(d.startTimeSeconds) &&
      typeof d.endTimeSeconds === "number" &&
      Number.isFinite(d.endTimeSeconds) &&
      d.endTimeSeconds > d.startTimeSeconds
    );
  });
  if (usable.length === 0) return null;
  usable.sort((a, b) => a.startTimeSeconds - b.startTimeSeconds);
  return usable;
}

/** Nearest-neighbor fallback window (spec §7 step 4). */
const NEAREST_NEIGHBOR_WINDOW_MS = 2000;

interface InternalDiarSegment {
  speakerId: string;
  startMs: number;
  endMs: number;
}

/**
 * Overlap-ms between a whisper segment and a diarizer segment, clamped to
 * >= 0 (spec §7 step 1).
 */
function overlapMs(
  w: { startMs: number; endMs: number },
  d: InternalDiarSegment,
): number {
  return Math.max(
    0,
    Math.min(w.endMs, d.endMs) - Math.max(w.startMs, d.startMs),
  );
}

/**
 * Winner = largest overlap. Tie-break: midpoint closer to the whisper
 * segment's midpoint, then the earlier (smaller startMs) diarizer segment
 * (spec §7 steps 2-3). Returns null when every diarizer segment has zero
 * overlap — the caller falls back to nearest-neighbor.
 */
function pickOverlapWinner(
  w: { startMs: number; endMs: number },
  diar: InternalDiarSegment[],
): InternalDiarSegment | null {
  let best: InternalDiarSegment | null = null;
  let bestOverlap = 0;
  const wMid = (w.startMs + w.endMs) / 2;

  for (const d of diar) {
    const overlap = overlapMs(w, d);
    if (overlap <= 0) continue;
    if (best === null || overlap > bestOverlap) {
      best = d;
      bestOverlap = overlap;
      continue;
    }
    if (overlap === bestOverlap) {
      const bestMid = (best.startMs + best.endMs) / 2;
      const dMid = (d.startMs + d.endMs) / 2;
      const bestDist = Math.abs(bestMid - wMid);
      const dDist = Math.abs(dMid - wMid);
      if (
        dDist < bestDist ||
        (dDist === bestDist && d.startMs < best.startMs)
      ) {
        best = d;
      }
    }
  }
  return best;
}

/**
 * Nearest diarizer segment by endpoint distance, within a bounded
 * look-around window either side. Null when nothing qualifies (spec §7 step
 * 4).
 */
function pickNearestWithinWindow(
  w: { startMs: number; endMs: number },
  diar: InternalDiarSegment[],
  windowMs: number,
): InternalDiarSegment | null {
  let best: InternalDiarSegment | null = null;
  let bestDist = Number.POSITIVE_INFINITY;

  for (const d of diar) {
    const dist = Math.min(
      Math.abs(w.startMs - d.startMs),
      Math.abs(w.startMs - d.endMs),
      Math.abs(w.endMs - d.startMs),
      Math.abs(w.endMs - d.endMs),
    );
    if (
      dist < bestDist ||
      (dist === bestDist && best && d.startMs < best.startMs)
    ) {
      best = d;
      bestDist = dist;
    }
  }
  return best && bestDist <= windowMs ? best : null;
}

/**
 * Turns shorter than this are "short turns" (issue #259). FluidAudio's
 * default config drops every output turn under 1.0 s
 * (`OfflineDiarizerConfig.minSegmentDuration`). Then a short isolated
 * reply ("yes", "thanks") gets no turn and its row stays unlabeled. The
 * helper now keeps all turns. Speaker cuts, mixed-chunk detection, the
 * aligner split and the stored turns still use only the turns of 1 s or
 * more, so these steps do not change.
 */
const SHORT_TURN_MS = 1000;

function isShortTurn(d: DiarizerSegment): boolean {
  return (d.endTimeSeconds - d.startTimeSeconds) * 1000 < SHORT_TURN_MS;
}

/**
 * A short turn that a label may use. FluidAudio gives a turn with no
 * clustering votes (no embedding in any window that covers it) to cluster
 * 0 by a tie-break, with qualityScore 0. Such a turn names no speaker, so
 * it is used only when the diarizer found one speaker (the tie-break then
 * has one choice). Measured on 5 meetings: every short turn with
 * qualityScore 0 was speaker "S1"; a re-embed of the span (FluidAudio
 * zeroVoteReembed) moved a fictional 0.6 s reply to the wrong speaker.
 */
function usableShortTurns(diarSegments: DiarizerSegment[]): DiarizerSegment[] {
  const oneSpeaker = new Set(diarSegments.map((d) => d.speakerId)).size === 1;
  return diarSegments.filter(
    (d) => isShortTurn(d) && (oneSpeaker || (d.qualityScore ?? 0) > 0),
  );
}

/** The turns of 1 s or more: the input of the cuts and the aligner split. */
export function longTurns(diarSegments: DiarizerSegment[]): DiarizerSegment[] {
  return diarSegments.filter((d) => !isShortTurn(d));
}

function toInternal(diarSegments: DiarizerSegment[]): InternalDiarSegment[] {
  return diarSegments.map((d) => ({
    speakerId: d.speakerId,
    startMs: d.startTimeSeconds * 1000,
    endMs: d.endTimeSeconds * 1000,
  }));
}

/** The winner of one span, and whether a short turn decided it. */
export interface SpeakerWinner {
  speakerId: string;
  fromShortTurn: boolean;
}

/**
 * The diarizer speaker that "wins" one system span. Spec §7 steps 1-4 on
 * the long turns: the largest-overlap turn, else a nearest turn within the
 * 2 s window. Then (issue #259) the largest-overlap usable short turn
 * (`usableShortTurns`). A short turn never wins by distance: it must
 * overlap the span. The short turns
 * come from the same clustering pass as the long turns, so their speaker
 * ids are the same speakers. Null when nothing qualifies. Shared by
 * `assignSpeakerLabels` and the phase 4b align path
 * (specs/meeting-transcription-v2.md §3.6), which labels the unsplit
 * chunks and the align-fallback chunks with the same rule.
 */
export function speakerWinnerFor(
  span: { startMs: number; endMs: number },
  diarSegments: DiarizerSegment[],
): SpeakerWinner | null {
  const long = toInternal(longTurns(diarSegments));
  const longWinner =
    pickOverlapWinner(span, long) ??
    pickNearestWithinWindow(span, long, NEAREST_NEIGHBOR_WINDOW_MS);
  if (longWinner) {
    return { speakerId: longWinner.speakerId, fromShortTurn: false };
  }
  const short = toInternal(usableShortTurns(diarSegments));
  const shortWinner = pickOverlapWinner(span, short);
  return shortWinner
    ? { speakerId: shortWinner.speakerId, fromShortTurn: true }
    : null;
}

/**
 * Label numbers in first-appearance order (spec §7 step 5), in two passes:
 * first the winners from long turns (the numbers stay as they were before
 * the short turns, issue #259), then the winners from short turns. A
 * speaker heard only in short turns gets the next free number.
 */
export function numberSpeakers(
  winners: (SpeakerWinner | null)[],
): Map<string, number> {
  const indexBySpeaker = new Map<string, number>();
  for (const fromShortTurn of [false, true]) {
    for (const w of winners) {
      if (!w || w.fromShortTurn !== fromShortTurn) continue;
      if (!indexBySpeaker.has(w.speakerId)) {
        indexBySpeaker.set(w.speakerId, indexBySpeaker.size + 1);
      }
    }
  }
  return indexBySpeaker;
}

/**
 * Assign `speaker_label` values to whisper (system-channel) segments from a
 * diarizer segment list, per spec §7. Pure and deterministic: same inputs,
 * same output, no randomness in any tie-break.
 *
 * `whisperSegments` must be ordered by `idx` (ascending startMs) — label
 * numbering (step 5) walks them in the given order to find each speaker's
 * first appearance.
 */
export function assignSpeakerLabels(
  whisperSegments: WhisperSegmentForDiarization[],
  diarSegments: DiarizerSegment[],
): SpeakerLabelAssignment[] {
  const winners = whisperSegments.map((w) => speakerWinnerFor(w, diarSegments));
  // Not diarizer-clustering order. A single distinct speaker maps to
  // index 1 (the collapse rule, step 6).
  const indexBySpeaker = numberSpeakers(winners);

  return whisperSegments.map((w, i) => {
    const winner = winners[i];
    const speakerLabel = winner
      ? String(indexBySpeaker.get(winner.speakerId))
      : null;
    return { id: w.id, speakerLabel };
  });
}

// ---------------------------------------------------------------------------
// Pipeline integration (spec §9)
// ---------------------------------------------------------------------------

export type ExecFileFn = (
  file: string,
  args: string[],
  options: { timeout?: number; maxBuffer?: number },
) => Promise<{ stdout: string; stderr: string }>;

export const defaultExecFile: ExecFileFn = promisify(execFileCb) as ExecFileFn;

export interface DiarizeDeps {
  /** Resolve the fluidaudio-diarize binary path. Null = not found/built. */
  resolveBinaryPath: () => string | null;
  /** Resolve the bundled models dir (spec §4). Null = missing from bundle. */
  resolveModelsDirPath: () => string | null;
  /** Spawn the helper and collect its output. Injected for tests. */
  execFile: ExecFileFn;
  /** Dictation-priority lease, same source as MeetingTranscriber's. */
  isDictationActive?: () => boolean;
}

export function createDefaultDiarizeDeps(): DiarizeDeps {
  return {
    resolveBinaryPath: getFluidAudioDiarizeBinaryPath,
    resolveModelsDirPath: getFluidAudioModelsDirPath,
    execFile: defaultExecFile,
    isDictationActive,
  };
}

/** Probe timeout — cheap, local-only check, generous but bounded. */
const PROBE_TIMEOUT_MS = 30_000;
/** Diarization timeout floor (spec §11): duration x 1.0, minimum 120s. */
const MIN_TIMEOUT_MS = 120_000;
/** Bounds the helper's JSON stdout for a long meeting's full segment list. */
const DIARIZE_MAX_BUFFER = 8 * 1024 * 1024;

interface SystemSegmentRow {
  id: string;
  start_ms: number;
  end_ms: number;
}

/**
 * Run the fluidaudio-diarize binary against one meeting's `system.wav` and
 * return its turns — or null on any expected failure (missing wav, binary,
 * models, a failed probe or run, malformed JSON). Every failure logs an
 * info line and degrades to the old behavior; this function never throws in
 * normal operation. No database access: the caller supplies the meeting
 * duration (specs/meeting-transcription-v2.md §3.4).
 *
 * The skips are info, not warnings (diarization is default-on since the
 * phase 4 decision): a build without the binary or a mic-only meeting is a
 * normal state, not a fault, and must not alarm in the server log. The UI
 * surfaces availability through GET /diarization/status, not the log.
 */
/** Parsed diarizer payload: turns + optional per-speakerId 256-dim embeddings. */
export interface DiarizerOutput {
  segments: DiarizerSegment[];
  embeddings: Record<string, number[]>;
}

/**
 * Parse `fluidaudio-diarize` stdout. Accepts both the `--with-embeddings`
 * object `{ segments, embeddings }` and the legacy bare array `[...]` so
 * older binaries and test stubs stay 100% compatible.
 */
export function parseDiarizerStdout(stdout: string): DiarizerOutput | null {
  try {
    const parsed: unknown = JSON.parse(stdout);
    if (Array.isArray(parsed)) {
      const segments = sanitizeDiarizerTurns(parsed);
      return segments ? { segments, embeddings: {} } : null;
    }
    if (typeof parsed === "object" && parsed !== null) {
      const obj = parsed as {
        segments?: unknown;
        embeddings?: unknown;
      };
      if (!Array.isArray(obj.segments)) return null;
      const segments = sanitizeDiarizerTurns(obj.segments);
      if (!segments) return null;
      const embeddings: Record<string, number[]> = {};
      if (typeof obj.embeddings === "object" && obj.embeddings !== null) {
        for (const [k, v] of Object.entries(
          obj.embeddings as Record<string, unknown>,
        )) {
          if (
            Array.isArray(v) &&
            v.length > 0 &&
            v.every((x) => typeof x === "number" && Number.isFinite(x))
          ) {
            embeddings[k] = v as number[];
          }
        }
      }
      return { segments, embeddings };
    }
    return null;
  } catch {
    return null;
  }
}

/**
 * Run `fluidaudio-diarize --with-embeddings` against `system.wav` and return
 * both turns and per-speakerId 256-dim embeddings (or null on expected skip/failure).
 */
export async function runDiarizerWithEmbeddings(
  audioDir: string,
  durationMs: number,
  deps: DiarizeDeps = createDefaultDiarizeDeps(),
  yieldsToDictation = true,
): Promise<DiarizerOutput | null> {
  const wavPath = join(audioDir, SYSTEM_WAV);
  if (!existsSync(wavPath)) {
    log.info(`diarization skipped, no ${SYSTEM_WAV} at ${wavPath}`);
    return null;
  }

  const binaryPath = deps.resolveBinaryPath();
  if (!binaryPath) {
    log.info("diarization skipped, fluidaudio-diarize binary not found");
    return null;
  }

  const modelsDir = deps.resolveModelsDirPath();
  if (!modelsDir) {
    log.info("diarization skipped, models missing from bundle");
    return null;
  }

  if (yieldsToDictation) {
    await waitForDictationIdle({ isDictationActive: deps.isDictationActive });
  }

  let probeStdout: string;
  try {
    const probe = await deps.execFile(
      binaryPath,
      ["--probe", "--models-dir", modelsDir],
      { timeout: PROBE_TIMEOUT_MS, maxBuffer: 1024 * 1024 },
    );
    probeStdout = probe.stdout.trim();
  } catch (err) {
    log.warn(`diarization probe failed: ${String(err)}`);
    return null;
  }
  if (probeStdout !== "READY") {
    log.warn(
      `diarization models missing from bundle (${probeStdout || "no output"}), skipping`,
    );
    return null;
  }

  const timeoutMs = Math.max(MIN_TIMEOUT_MS, durationMs);

  let stdout: string;
  try {
    const result = await deps.execFile(
      binaryPath,
      [wavPath, "--models-dir", modelsDir, "--with-embeddings"],
      { timeout: timeoutMs, maxBuffer: DIARIZE_MAX_BUFFER },
    );
    stdout = result.stdout;
  } catch (err) {
    log.warn(`diarization run failed: ${String(err)}`);
    return null;
  }

  const parsed = parseDiarizerStdout(stdout);
  if (!parsed) {
    log.warn("diarization returned malformed JSON or no usable turns");
    return null;
  }
  return parsed;
}

export async function runDiarizer(
  audioDir: string,
  durationMs: number,
  deps: DiarizeDeps = createDefaultDiarizeDeps(),
  yieldsToDictation = true,
): Promise<DiarizerSegment[] | null> {
  const out = await runDiarizerWithEmbeddings(
    audioDir,
    durationMs,
    deps,
    yieldsToDictation,
  );
  return out?.segments ?? null;
}

/**
 * Map FluidAudio's raw `speakerId`s to normalized labels ("1", "2", ...) in
 * first-appearance order across `diarSegments`, compute each label's total
 * speech duration, and persist L2-normalized embeddings into
 * `meeting_speaker_embeddings`.
 */
export function persistClusterEmbeddings(
  meetingId: string,
  diarSegments: DiarizerSegment[],
  rawEmbeddings: Record<string, number[]>,
): void {
  if (Object.keys(rawEmbeddings).length === 0) return;
  const db = getDb();
  // Match the exact numbering used by `assignSpeakerLabels` (first appearance
  // across the sorted turns, preferring turns that actually own segments).
  const segRows = db
    .prepare(
      `SELECT start_ms, end_ms, speaker_label FROM meeting_segments
       WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL
       ORDER BY start_ms, idx`,
    )
    .all(meetingId) as unknown as {
    start_ms: number;
    end_ms: number;
    speaker_label: string;
  }[];

  // Map raw speakerId -> normalized speaker_label by best overlap against the
  // already-persisted system segments, falling back to first-appearance order.
  const idToLabel = new Map<string, string>();
  const speechMsByLabel = new Map<string, number>();

  if (segRows.length > 0) {
    const overlap = new Map<string, Map<string, number>>();
    for (const seg of segRows) {
      const dur = Math.max(0, seg.end_ms - seg.start_ms);
      speechMsByLabel.set(
        seg.speaker_label,
        (speechMsByLabel.get(seg.speaker_label) ?? 0) + dur,
      );
      for (const d of diarSegments) {
        const dStart = d.startTimeSeconds * 1000;
        const dEnd = d.endTimeSeconds * 1000;
        const ov = Math.max(
          0,
          Math.min(seg.end_ms, dEnd) - Math.max(seg.start_ms, dStart),
        );
        if (ov <= 0) continue;
        let byLbl = overlap.get(d.speakerId);
        if (!byLbl) {
          byLbl = new Map<string, number>();
          overlap.set(d.speakerId, byLbl);
        }
        byLbl.set(seg.speaker_label, (byLbl.get(seg.speaker_label) ?? 0) + ov);
      }
    }
    for (const [speakerId, byLbl] of overlap) {
      let bestLabel: string | null = null;
      let bestOv = 0;
      for (const [lbl, ov] of byLbl) {
        if (ov > bestOv) {
          bestOv = ov;
          bestLabel = lbl;
        }
      }
      if (bestLabel) idToLabel.set(speakerId, bestLabel);
    }
  }

  const entries: {
    label: string;
    embedding: Float32Array;
    speechMs: number;
  }[] = [];
  const seenLabels = new Set<string>();
  for (const [speakerId, vec] of Object.entries(rawEmbeddings)) {
    const label = idToLabel.get(speakerId);
    if (!label || seenLabels.has(label)) continue;
    const norm = normalizeEmbedding(vec);
    if (!norm) continue;
    seenLabels.add(label);
    entries.push({
      label,
      embedding: norm,
      speechMs: speechMsByLabel.get(label) ?? 0,
    });
  }
  if (entries.length === 0) return;

  try {
    saveMeetingSpeakerEmbeddings(db, meetingId, entries);
  } catch (err) {
    log.warn(
      `meeting ${meetingId}: failed to save speaker embeddings: ${String(err)}`,
    );
  }
}

/**
 * Persist `speaker_label` values for one meeting's already-transcribed
 * system segments from turns the caller already has (specs/meeting-
 * transcription-v2.md §3.4: the transcribe job runs the binary once and
 * labels with the same turns). Explicit NULL write for every row (spec §7
 * step 7). Never throws: a failed write logs and leaves the labels NULL.
 */
export function applyDiarization(
  meetingId: string,
  diarSegments: DiarizerSegment[],
  rawEmbeddings?: Record<string, number[]>,
): void {
  const db = getDb();
  const rows = db
    .prepare(
      `SELECT id, start_ms, end_ms FROM meeting_segments
       WHERE meeting_id = ? AND source = 'system' ORDER BY idx`,
    )
    .all(meetingId) as unknown as SystemSegmentRow[];

  const whisperSegments: WhisperSegmentForDiarization[] = rows.map((r) => ({
    id: r.id,
    startMs: r.start_ms,
    endMs: r.end_ms,
  }));
  const assignments = assignSpeakerLabels(whisperSegments, diarSegments);

  const update = db.prepare(
    "UPDATE meeting_segments SET speaker_label = ? WHERE id = ?",
  );
  // The raw turns go in the same transaction as the labels they derive
  // (specs/meeting-transcription-v2.md §3.4): the measurement counts
  // multi-speaker chunks from them. A re-transcribe deletes them with the
  // old segments and re-diarizes — the stored turns are for the measurement,
  // not a cache. Only the long turns go in (issue #259): the measurement
  // keeps the same input as before the helper kept short turns.
  const stored = longTurns(diarSegments);
  const clearTurns = db.prepare(
    "DELETE FROM meeting_diarizer_turns WHERE meeting_id = ?",
  );
  const insertTurn = db.prepare(
    `INSERT INTO meeting_diarizer_turns
       (meeting_id, idx, speaker_id, start_ms, end_ms)
     VALUES (?, ?, ?, ?, ?)`,
  );
  try {
    withTransaction(db, () => {
      for (const a of assignments) update.run(a.speakerLabel, a.id);
      clearTurns.run(meetingId);
      for (let i = 0; i < stored.length; i += 1) {
        const t = stored[i];
        insertTurn.run(
          meetingId,
          i,
          t.speakerId,
          Math.round(t.startTimeSeconds * 1000),
          Math.round(t.endTimeSeconds * 1000),
        );
      }
    });
  } catch (err) {
    log.warn(
      `meeting ${meetingId}: failed to persist speaker labels: ${String(err)}`,
    );
    return;
  }

  log.info(
    `meeting ${meetingId}: diarization labeled ${assignments.filter((a) => a.speakerLabel).length}/${assignments.length} system segments`,
  );

  if (rawEmbeddings && Object.keys(rawEmbeddings).length > 0) {
    persistClusterEmbeddings(meetingId, diarSegments, rawEmbeddings);
  }
}

/**
 * Run the diarization pass for one meeting's `system.wav` and persist
 * per-segment `speaker_label` values (the standalone POST /:id/diarize
 * path, spec §9). Composes `runDiarizer` + `applyDiarization`. Every
 * expected failure mode (spec §9-10) logs a warning and returns — this
 * function never throws in normal operation, so the `.catch` at its call
 * sites is defense-in-depth, not the primary error path.
 */
export async function runDiarizationPass(
  meetingId: string,
  audioDir: string,
  deps: DiarizeDeps = createDefaultDiarizeDeps(),
): Promise<void> {
  // Timeout input: `meetings.duration_ms` is the primary source; fall back
  // to the system channel's own last segment end when it's unset (e.g. a
  // still-recording edge case shouldn't happen here, but costs nothing to
  // guard).
  const db = getDb();
  const durationRow = db
    .prepare("SELECT duration_ms FROM meetings WHERE id = ?")
    .get(meetingId) as { duration_ms: number | null } | undefined;
  const durationMs =
    durationRow?.duration_ms ??
    (
      db
        .prepare(
          `SELECT end_ms FROM meeting_segments
         WHERE meeting_id = ? AND source = 'system'`,
        )
        .all(meetingId) as unknown as { end_ms: number }[]
    ).reduce((max, r) => Math.max(max, r.end_ms), 0);

  const diarOut = await runDiarizerWithEmbeddings(audioDir, durationMs, deps);
  if (diarOut === null) return;
  applyDiarization(meetingId, diarOut.segments, diarOut.embeddings);
  try {
    runAutoSpeakerId(db, meetingId);
  } catch (err) {
    log.warn(`meeting ${meetingId}: auto speaker id failed: ${String(err)}`);
  }
}

// ---------------------------------------------------------------------------
// Model readiness probe (spec §8, simplified 2026-08-25).
//
// Models are pre-bundled (spec §4) — there's no download to orchestrate or
// progress to poll any more. The settings UI still wants a real
// "ready"/"not ready" signal instead of assuming (same reasoning as
// system-audio-probe.ts avoiding assuming TCC grant state), so this stays as
// a plain, stateless probe: run `--probe --models-dir <dir>` fresh on every
// call and report the result. No persisted module state, no polling.
// ---------------------------------------------------------------------------

export type DiarizationReadiness =
  | "ready"
  | "not-ready"
  | "unavailable"
  | "error";

export interface DiarizationReadinessResult {
  status: DiarizationReadiness;
  error?: string;
}

/**
 * `--probe --models-dir <dir>` (spec §4): no network, no diarization,
 * reports whether the bundled models actually load. `unavailable` covers
 * both the build/packaging gaps this can hit — binary not built, or models
 * missing from the bundle — since either one means the same thing to a user
 * looking at the settings toggle: diarization isn't usable on this install.
 */
export async function probeDiarizationModels(
  deps: Pick<
    DiarizeDeps,
    "resolveBinaryPath" | "resolveModelsDirPath" | "execFile"
  > = createDefaultDiarizeDeps(),
): Promise<DiarizationReadinessResult> {
  const binaryPath = deps.resolveBinaryPath();
  const modelsDir = deps.resolveModelsDirPath();
  if (!binaryPath || !modelsDir) {
    return { status: "unavailable" };
  }
  try {
    const { stdout } = await deps.execFile(
      binaryPath,
      ["--probe", "--models-dir", modelsDir],
      { timeout: PROBE_TIMEOUT_MS, maxBuffer: 1024 * 1024 },
    );
    return stdout.trim() === "READY"
      ? { status: "ready" }
      : { status: "not-ready" };
  } catch (err) {
    return { status: "error", error: String(err) };
  }
}
