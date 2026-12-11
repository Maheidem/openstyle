import { closeSync, existsSync, openSync, readFileSync, rmSync } from "node:fs";
import { dirname, join, resolve, sep } from "node:path";
import { zValidator } from "@hono/zod-validator";
import { isVocabLeak, TERMS_MARKER } from "@openstyle/stt";
import { createAppLogger, errorMessage } from "@openstyle/utils";
import {
  CALENDAR_MAX_ATTENDEES,
  calendarEventSchema,
  MEETINGS_DIR_NAME,
  type MeetingDetail,
  type MeetingStage,
  type MeetingTitleSource,
  MIC_WAV,
  meetingBatchErrorSchema,
  meetingBatchStateSchema,
  meetingDetailResponseSchema,
  meetingFolderErrorSchema,
  meetingFolderFilterSchema,
  meetingFolderIdSchema,
  meetingListResponseSchema,
  meetingStartResponseSchema,
  meetingSummaryVersionsResponseSchema,
  meetingTitleGenerateErrorSchema,
  meetingTitleGenerateResponseSchema,
  type StartRunResponse,
  SYNC_JSON,
  SYSTEM_WAV,
  startMeetingBatchSchema,
} from "@openstyle/validations";
import { type Context, Hono } from "hono";
import { z } from "zod";
import {
  parseWavHeader,
  readWavInfo,
  sliceWav,
  type WavInfo,
  wavDurationMs,
} from "../lib/audio/wav.js";
import { kickLedgerBackfill } from "../lib/chat/loop/ledger.js";
import { getDb, withTransaction } from "../lib/db.js";
import {
  isDictationActive,
  type WaitForDictationIdleOptions,
  waitForDictationIdle,
} from "../lib/dictation-activity.js";
import { callStructured } from "../lib/llm/gateway.js";
import {
  GatewayError,
  ModelUnavailableError,
} from "../lib/llm/gateway-errors.js";
import { createRunAdmin } from "../lib/llm/recorder.js";
import {
  createBatchQueue,
  type DirectOutcome,
  type StageOutcome,
} from "../lib/meetings/batch-queue.js";
import { meetingBiasTerms } from "../lib/meetings/bias-terms.js";
import {
  applyDiarization,
  createDefaultDiarizeDeps,
  type DiarizeDeps,
  type DiarizerSegment,
  getMeetingDiarizationEnabledSetting,
  longTurns,
  numberSpeakers,
  persistClusterEmbeddings,
  probeDiarizationModels,
  runDiarizationPass,
  runDiarizerWithEmbeddings,
  type SpeakerWinner,
  speakerWinnerFor,
} from "../lib/meetings/diarize.js";
import { scheduleFolderCuration } from "../lib/meetings/folder-standing.js";
import {
  folderScopeIds,
  meetingFolderExists,
} from "../lib/meetings/folders.js";
import {
  claimJob,
  getJob,
  getJobKind,
  hasJob,
  isCancelRequested,
  listJobs,
  type MeetingJobKind,
  releaseJob,
  requestCancel,
  setProgress,
  waitForRelease,
} from "../lib/meetings/job-registry.js";
import { resolveMeetingLanguage } from "../lib/meetings/language.js";
import { startLive, stopLive } from "../lib/meetings/live/loop.js";
import {
  isRecordingPaused,
  setRecordingPaused,
} from "../lib/meetings/live/pause.js";
import { getLive } from "../lib/meetings/live/store.js";
import {
  type GenerateTitleDeps,
  generateMeetingTitle,
} from "../lib/meetings/meeting-title.js";
import {
  isMixedChunk,
  segmentWavFile,
  splitAlignedChunk,
} from "../lib/meetings/segmenter.js";
import { runAutoSpeakerId } from "../lib/meetings/speaker-auto-id.js";
import {
  carrySpeakerRows,
  type LabeledSpan,
  matchSpeakerLabels,
  type SpeakerRow,
} from "../lib/meetings/speaker-carry.js";
import { patchMeetingSpeaker } from "../lib/meetings/speaker-names.js";
import {
  folderMeetingsNeeding,
  needsStage,
  stageBlock,
} from "../lib/meetings/stage-needs.js";
import {
  calendarColumnValues,
  getMeetingRow,
  type MeetingRow,
  meetingDisplayStatus,
  omitCalendarColumns,
  parseLostNames,
  toCalendarEvent,
} from "../lib/meetings/store.js";
import { saveMeetingSummary } from "../lib/meetings/summary-store.js";
import { getMeetingTags } from "../lib/meetings/tags.js";
import {
  repairSystemTrack,
  trackRepairState,
} from "../lib/meetings/track-repair.js";
import {
  type ChunkResult,
  createDefaultTranscriberDeps,
  type MeetingSttModelOverride,
  MeetingTranscriber,
  type TranscriberDeps,
} from "../lib/meetings/transcriber.js";
import {
  loadMergedTranscript,
  type SegmentRow,
  writeTranscriptMarkdown,
} from "../lib/meetings/transcript-io.js";
import {
  attachSpeechSpans,
  detectSpeechSpans,
  type VadDeps,
} from "../lib/meetings/vad.js";
import { realSleep } from "../lib/meetings/workflow/context.js";
import {
  getMeetingEnhanceAutoRunSetting,
  type RunnerDeps,
  startRun,
} from "../lib/meetings/workflow/runner.js";
import { MeetingSummarySchema } from "../lib/meetings/workflow/schemas.js";
import {
  alignerLanguageFor,
  isAlignerModelReady,
  maybeStartAlignerDownload,
  modelHasNativeWordTimestamps,
} from "../lib/mlx-asr/aligner.js";
import {
  isAppleSiliconMac,
  MLX_ASR_PROVIDER_ID,
} from "../lib/mlx-asr/constants.js";
import {
  alignWithMlxAsr,
  canRunMlxAsr,
  type MlxAlignedWord,
} from "../lib/mlx-asr/server.js";
import { getDefaultModels } from "../lib/providers.js";
import { notifyMeetingChanged } from "../lib/search/notify.js";
import { getProvider } from "../lib/streaming/registry.js";
import { loadVocabularyTerms } from "../lib/vocabulary.js";
import { mergeContextVocabTerms } from "../lib/vocabulary-bias.js";
import { WHISPER_PROVIDER_ID } from "../lib/whisper/constants.js";
import { meetingFolderOverview } from "./meeting-folder-overview.js";
import { meetingFolderStanding } from "./meeting-folder-standing.js";
import { meetingFolderSuggest } from "./meeting-folder-suggest.js";
import { meetingFolders, meetingMoves } from "./meeting-folders.js";
import { meetingTagEdit, meetingTagList } from "./meeting-tags.js";

/**
 * Internal endpoints backing Meeting Mode. The Electron main process (the
 * recorder) owns the audio files on disk; these routes own the DB rows —
 * start/stop lifecycle, the boot-time orphan sweep, list/detail reads, and
 * the transcription/summary pipeline (segmenter → transcriber → merge →
 * summarize).
 */

const log = createAppLogger("meetings");

/**
 * The meetings root the recorder writes into: `<userData>/meetings/`. The
 * server anchors app-data paths off the DB file's directory (same pattern as
 * lib/config.ts resolveConfigPath). Null when no DB path is configured.
 */
function meetingsRootDir(): string | null {
  const dbPath = process.env.OPENSTYLE_DB_PATH ?? process.env.FREESTYLE_DB_PATH;
  if (!dbPath) return null;
  return resolve(join(dirname(dbPath), MEETINGS_DIR_NAME));
}

/**
 * Test seam: the transcriber's dependency factory and the workflow
 * dependencies are swappable so route tests never touch real STT/LLM
 * providers.
 */
interface MeetingsTestOverrides {
  createTranscriberDeps?: typeof createDefaultTranscriberDeps;
  /** I4b (spec §3.6): the aligner call, injectable so route tests never
   * spawn a worker. Default is the real MLX align path. */
  alignChunk?: (
    wav: Uint8Array,
    text: string,
    language: string,
  ) => Promise<MlxAlignedWord[]>;
  /** The align pass's dictation-idle wait: timing knobs only (idle window,
   * poll, clock, sleep), so route tests do not wait out the real 15 s
   * window. The activity source stays the real `isDictationActive`. */
  alignDictationWait?: Omit<WaitForDictationIdleOptions, "isDictationActive">;
  /** I4b: force/forbid the aligner gate in tests (default: the real check).
   * `isAlignerModelReady` and `isAppleSiliconMac` are the other two gate
   * inputs; both are true on this Mac, so a test that wants the fallback
   * passes `alignerReady: false` (or vice versa). The align tests pass the
   * two platform inputs explicitly so they run on Linux CI too. */
  alignerReady?: boolean;
  /** I4b: the gate's `isAppleSiliconMac()` input (default: the real check;
   * the align tests pass true so they are platform-neutral). */
  appleSilicon?: boolean;
  /** I4b: the gate's `canRunMlxAsr()` input (default: the real check). */
  canRunMlx?: boolean;
  /** I4b: the automatic-download trigger (default: the real one). */
  startAlignerDownload?: () => boolean;
  /** Injected into both the pre-flight probe and the real diarization pass
   * on POST /:id/diarize AND the diarization pass inside the transcribe
   * job (after all chunks, before the status flip), mirroring how
   * `meeting-diarize-pipeline.test.ts` drives `runDiarizationPass`
   * directly — a single fake deps object exercises the pre-flight check,
   * the real run, and the follow-up count query together. */
  diarizeDeps?: DiarizeDeps;
  /** The VAD gate helper deps inside runTranscribeJob (default: the real
   * fluidaudio-diarize binary and bundled silero-vad model). */
  vadDeps?: VadDeps;
  /** Merged into the production workflow dependencies by the runner. It
   * serves POST /:id/enhance, POST /:id/summarize and the auto-run call site
   * inside runTranscribeJob, so route tests never touch a real LLM provider. */
  workflowDeps?: RunnerDeps;
}
let testOverrides: MeetingsTestOverrides = {};
export function __setMeetingsTestOverrides(
  overrides: MeetingsTestOverrides = {},
): void {
  testOverrides = overrides;
}
/** The workflow dependencies of the test seam, for the sibling run router. */
export function getWorkflowTestDeps(): RunnerDeps | undefined {
  return testOverrides.workflowDeps;
}

// ---------------------------------------------------------------------------
// Audio + sync helpers
// ---------------------------------------------------------------------------

/**
 * Issue #170: what the meeting page shows for the two tracks, from
 * `sync.json`. A repair (done, or to do at the next transcription) gives the
 * info note. A bad ratio without a repair gives the warning. A recording
 * that runs, a missing file or a broken file gives neither. The recorder
 * writes the final counts at stop.
 */
function loadTrackState(row: {
  status: string;
  audio_dir: string | null;
}): Pick<MeetingDetail, "track_ratio_warning" | "track_repair"> {
  const none = { track_ratio_warning: null, track_repair: null };
  if (!row.audio_dir || row.status === "recording") return none;
  let journal: unknown;
  try {
    journal = JSON.parse(readFileSync(join(row.audio_dir, SYNC_JSON), "utf8"));
  } catch {
    return none;
  }
  if (journal === null || typeof journal !== "object") return none;
  const state = trackRepairState(journal as Record<string, unknown>);
  return {
    track_ratio_warning: state.ratioWarning,
    track_repair: state.repair,
  };
}

/**
 * Phase A1 persist-time leak check (specs/meeting-transcription-quality.md
 * §3.1): a chunk whose text is overwhelmingly drawn from the vocabulary list
 * is stored as `status='filtered'`, `text=NULL` instead of the model's fake
 * echo. Shared by both write paths (the main job's persistChunk and
 * retry-failed's inline UPDATE) so the check can't drift between them.
 */
function leakCheckedTextAndStatus(
  chunk: Pick<ChunkResult, "status" | "text" | "context">,
  vocabTerms: string[],
): { text: string | null; status: string } {
  if (chunk.status !== "ok" || !chunk.text) {
    return { text: chunk.text, status: chunk.status };
  }
  // Phase A1: the classic terms-only leak (label-less echo of the term
  // list). Real speech is almost never drawn this strongly from a
  // proper-noun vocabulary.
  if (isVocabLeak(chunk.text, vocabTerms)) {
    return { text: null, status: "filtered" };
  }
  // Phase 3b (specs/meeting-transcription-v2.md §3.1): the FULL-prompt
  // echo — "Technical terms: A, B, C <context words>" — dilutes below
  // the terms-only threshold (its context words are not terms) and is
  // what the transcriber's echo guard retries away. What a stubborn
  // model still stores must be caught here. It carries the prompt's
  // label (boilerplate, never speech) AND is overwhelmingly drawn from
  // the prompt that was really sent (terms+context). Both together: a
  // real sentence that happens to say "terms:" or that rhymes with the
  // previous chunk's words is kept.
  if (
    TERMS_MARKER.test(chunk.text) &&
    isVocabLeak(
      chunk.text,
      chunk.context ? [...vocabTerms, chunk.context] : vocabTerms,
    )
  ) {
    return { text: null, status: "filtered" };
  }
  return { text: chunk.text, status: chunk.status };
}

/**
 * The 409 text for a meeting whose slot is already held. Names the REAL
 * job kind (from the job registry), so the UI never reads a running
 * Enhance pass as a transcription. `hasJob` implies a kind exists, so the
 * fallback only guards a state the registry invariants make impossible.
 */
function runningJobMessage(kind: MeetingJobKind | null): string {
  switch (kind) {
    case "enhance":
      return "Enhance is already running";
    case "summarize":
      return "Summarize is already running";
    case "diarize":
      return "Speaker identification is already running";
    case "retry-failed":
      return "Retrying failed chunks is already running";
    case "transcribe":
    default:
      return "Transcription is already running";
  }
}

function persistChunk(
  meetingId: string,
  chunk: ChunkResult,
  vocabTerms: string[],
): void {
  const { text, status } = leakCheckedTextAndStatus(chunk, vocabTerms);
  getDb()
    .prepare(
      `INSERT OR REPLACE INTO meeting_segments
         (id, meeting_id, source, idx, start_ms, end_ms, text, status)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    )
    .run(
      `${meetingId}:${chunk.source}:${chunk.idx}`,
      meetingId,
      chunk.source,
      chunk.idx,
      chunk.startMs,
      chunk.endMs,
      text,
      status,
    );
}

async function buildTranscriberDeps(
  extras: Pick<
    TranscriberDeps,
    "isDictationActive" | "onChunk" | "onProgress" | "shouldStop"
  >,
  modelOverride?: MeetingSttModelOverride,
  contextTerms: string[] = [],
): Promise<TranscriberDeps> {
  const factory =
    testOverrides.createTranscriberDeps ?? createDefaultTranscriberDeps;
  return factory(extras, modelOverride, contextTerms);
}

/** The background transcription job for one meeting. Never throws. */
/**
 * I4b (specs/meeting-transcription-v2.md §3.6): the per-meeting decision
 * for the system track. `align`: segment WITHOUT speaker cuts (the ASR
 * hears whole chunks) and split mixed chunks with the aligner after
 * transcription. `cut`: the phase 4 behavior (cut at speaker changes).
 * `plain`: no diarization turns at all (the pre-phase 4 path).
 */
type AlignPlan =
  | { mode: "align"; source: "native" }
  | { mode: "align"; source: "aligner"; languageName: string }
  | { mode: "cut"; reason: string }
  | { mode: "plain" };

/**
 * The §3.6 gate, in fallback order (each reason is the logged one, 3.6
 * step 4). When the active STT model supplies native word timestamps (e.g.
 * Cohere Transcribe 2), mixed chunks split directly on those words without
 * requiring `Qwen3-ForcedAligner` or a declared language; otherwise the
 * model-agnostic forced-aligner gate runs as before.
 */
function decideAlignPlan(input: {
  hasTurns: boolean;
  /** The meeting's resolved language code (undefined = not declared). */
  language: string | undefined;
  appleSilicon: boolean;
  canRun: boolean;
  alignerReady: boolean;
  nativeWordTimestamps?: boolean;
}): AlignPlan {
  if (!input.hasTurns) return { mode: "plain" };
  if (input.nativeWordTimestamps) {
    return { mode: "align", source: "native" };
  }
  if (!input.appleSilicon) {
    return {
      mode: "cut",
      reason: "the word-timing aligner needs Apple silicon",
    };
  }
  if (!input.canRun) {
    return {
      mode: "cut",
      reason: "the MLX runtime is not available",
    };
  }
  if (!input.alignerReady) {
    return {
      mode: "cut",
      reason: "the word-timing aligner is not downloaded yet",
    };
  }
  if (input.language === undefined) {
    return {
      mode: "cut",
      reason: "the meeting language is not declared",
    };
  }
  const name = alignerLanguageFor(input.language);
  if (!name) {
    return {
      mode: "cut",
      reason: `the aligner does not support the meeting language (${input.language})`,
    };
  }
  return { mode: "align", source: "aligner", languageName: name };
}

/**
 * I4b (spec §3.6 step 3): split the mixed system chunks of one finished
 * run with the aligner, persist the parts, and label every system row.
 * Never throws — any failure leaves the chunks as transcribed (single
 * rows) with the phase 4 winner labels. One info line per meeting: the
 * fallback reason (first one that occurs) or the align summary.
 */
async function runAlignPass(
  id: string,
  audioDir: string,
  systemResults: ChunkResult[],
  turns: DiarizerSegment[],
  plan: Extract<AlignPlan, { mode: "align" }>,
): Promise<void> {
  const db = getDb();
  const alignChunk =
    testOverrides.alignChunk ??
    ((wav: Uint8Array, text: string, language: string) =>
      alignWithMlxAsr({ audio: wav, text, language }));

  const stats = {
    calls: 0,
    alignMs: 0,
    fallbacks: 0,
    fallbackReason: "",
    cuts: 0,
    cutsDropped: 0,
    // 2.14.1: kept cuts whose two parts carried the same speaker label
    // and were merged back into one part.
    sameSpeakerMerges: 0,
    // Mixed chunks the split policy kept WHOLE (no sentence end to cut
    // on, or the aligner's words all map to one speaker). A policy
    // outcome, not a failure: the chunk keeps its winner-overlap label.
    keptWhole: 0,
    keptWholeReason: "",
  };
  const noteFallback = (reason: string): void => {
    stats.fallbacks += 1;
    if (!stats.fallbackReason) stats.fallbackReason = reason;
  };
  const noteKeptWhole = (reason: string): void => {
    stats.keptWhole += 1;
    if (!stats.keptWholeReason) stats.keptWholeReason = reason;
  };

  const alignedByIdx = new Map<
    number,
    Array<{ startMs: number; endMs: number; text: string; speakerId: string }>
  >();
  // Issue #259: the mixed-chunk test and the split use only the long
  // turns (as before the helper kept short turns). The labels below use
  // all turns (`speakerWinnerFor`).
  const splitTurns = longTurns(turns);

  let fd: number | null = null;
  let info: WavInfo | null = null;
  try {
    for (const r of systemResults) {
      if (r.status !== "ok" || !r.text.trim()) continue;
      if (!isMixedChunk(r.startMs, r.endMs, splitTurns)) continue;
      let words: MlxAlignedWord[];
      if (plan.source === "native") {
        if (!r.words || r.words.length === 0) {
          noteFallback("native word timestamps unavailable");
          continue;
        }
        words = r.words;
      } else {
        // An align call loads the aligner into the single MLX worker. That
        // evicts a local MLX dictation model, so yield to live dictation
        // before EACH call, like the transcriber does before a reload.
        // A cancel ends the wait and the pass: the chunks not yet aligned
        // keep their transcribed rows and phase 4 labels (the fallback).
        const aborted = await waitForDictationIdle({
          isDictationActive,
          shouldAbort: () => isCancelRequested(id),
          ...testOverrides.alignDictationWait,
        });
        if (aborted || isCancelRequested(id)) break;
        const t0 = Date.now();
        try {
          if (fd === null) {
            fd = openSync(join(audioDir, SYSTEM_WAV), "r");
            info = parseWavHeader(fd) as WavInfo;
          }
          const wav = sliceWav(fd, info!, r.startMs, r.endMs);
          words = await alignChunk(wav, r.text, plan.languageName);
        } catch (err) {
          const reason = err instanceof Error ? err.message : String(err);
          noteFallback(`align call failed (${reason})`);
          continue;
        }
        stats.calls += 1;
        stats.alignMs += Date.now() - t0;
      }
      const res = splitAlignedChunk(
        { startMs: r.startMs, endMs: r.endMs },
        words.map((w) => ({
          text: w.text,
          startMs: w.start * 1000,
          endMs: w.end * 1000,
        })),
        splitTurns,
        // The original ASR text: the parts keep its punctuation and
        // case (1:1 token mapping, spec 3.6 review fix).
        r.text,
      );
      stats.cutsDropped += res.cutsDropped;
      stats.sameSpeakerMerges += res.sameSpeakerMerges;
      if (res.parts.length >= 2) {
        alignedByIdx.set(r.idx, res.parts);
        stats.cuts += res.parts.length - 1;
      } else {
        // Decision (owner, 2026-10-07, spec 3.6): every candidate cut
        // needs a sentence end within one word; without one the chunk
        // stays whole and keeps its winner-overlap label. 2.14.1:
        // a kept cut whose parts carry the same speaker label merges
        // back to one part (the split did no visible work).
        noteKeptWhole(
          res.cutsDropped > 0
            ? "no sentence end to cut on"
            : res.sameSpeakerMerges > 0
              ? "the cut parts had the same speaker"
              : "the aligner's words all map to one speaker",
        );
      }
    }
  } catch (err) {
    noteFallback(
      `align setup failed (${err instanceof Error ? err.message : String(err)})`,
    );
  } finally {
    if (fd !== null) closeSync(fd);
  }

  // Combined label numbering (spec §7 step 5, extended for §3.6): walk the
  // system chunks in order; an aligned chunk contributes its PARTS' speakers
  // in time order, every other chunk contributes its overlap winner. First-
  // appearance order becomes "1", "2", ... — the parts and the unsplit
  // chunks number against the SAME map, so "2" means the same person both
  // ways. Then, in one transaction: replace each aligned chunk's row with
  // its parts (labels included) and label the rest.
  const rows = db
    .prepare(
      `SELECT id, idx, start_ms, end_ms FROM meeting_segments
       WHERE meeting_id = ? AND source = 'system' ORDER BY idx, start_ms, id`,
    )
    .all(id) as unknown as Array<{
    id: string;
    idx: number;
    start_ms: number;
    end_ms: number;
  }>;
  // Issue #259: a winner from a short turn numbers after every winner
  // from a long turn (`numberSpeakers`), so the old numbers stay.
  const rowWinner = new Map(
    rows.map((r) => [
      r.id,
      speakerWinnerFor({ startMs: r.start_ms, endMs: r.end_ms }, turns),
    ]),
  );
  const walk: (SpeakerWinner | null)[] = [];
  for (const r of rows) {
    const parts = alignedByIdx.get(r.idx);
    if (parts) {
      for (const p of parts)
        walk.push({ speakerId: p.speakerId, fromShortTurn: false });
    } else {
      walk.push(rowWinner.get(r.id) ?? null);
    }
  }
  const indexBySpeaker = numberSpeakers(walk);
  const labelOf = (speakerId: string): string =>
    String(indexBySpeaker.get(speakerId));
  const partLabels = new Map<string, string>();
  for (const r of rows) {
    for (const p of alignedByIdx.get(r.idx) ?? [])
      partLabels.set(`${r.idx}:${p.startMs}`, labelOf(p.speakerId));
  }

  try {
    const del = db.prepare("DELETE FROM meeting_segments WHERE id = ?");
    const insPart = db.prepare(
      `INSERT OR REPLACE INTO meeting_segments
         (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
       VALUES (?, ?, 'system', ?, ?, ?, ?, 'ok', ?)`,
    );
    const updLabel = db.prepare(
      "UPDATE meeting_segments SET speaker_label = ? WHERE id = ?",
    );
    withTransaction(db, () => {
      for (const r of rows) {
        const parts = alignedByIdx.get(r.idx);
        if (!parts) continue;
        del.run(r.id);
        parts.forEach((p, k) => {
          insPart.run(
            `${id}:system:${r.idx}:${k}`,
            id,
            r.idx,
            p.startMs,
            p.endMs,
            p.text,
            partLabels.get(`${r.idx}:${p.startMs}`) ?? null,
          );
        });
      }
      for (const r of rows) {
        if (alignedByIdx.has(r.idx)) continue;
        const winner = rowWinner.get(r.id);
        updLabel.run(winner ? labelOf(winner.speakerId) : null, r.id);
      }
    });
  } catch (err) {
    log.warn(`meeting ${id}: failed to persist aligned parts: ${String(err)}`);
    return;
  }

  const totalParts = [...alignedByIdx.values()].reduce(
    (a, p) => a + p.length,
    0,
  );
  // The metrics parse this line (spec 3.6): the sentence-end cut stats
  // (Decision, owner 2026-10-07) ride along as cut(s)/dropped(s)/
  // kept whole; the 2.14.1 same-speaker merge count rides along after
  // "kept whole" (the metrics' regex reads up to the reason, unanchored).
  const detail = `${stats.cuts} cut(s), ${stats.cutsDropped} dropped(s), ${stats.keptWhole} kept whole, ${stats.sameSpeakerMerges} same-speaker merge(s)`;
  const firstReason = stats.fallbackReason || stats.keptWholeReason;
  const logLine =
    alignedByIdx.size > 0 ||
    stats.calls > 0 ||
    stats.fallbacks > 0 ||
    stats.keptWhole > 0
      ? `meeting ${id}: aligner split ${alignedByIdx.size} mixed chunk(s) into ${totalParts} part(s), ${stats.calls} call(s) in ${(stats.alignMs / 1000).toFixed(1)} s, ${stats.fallbacks} fallback(s), ${detail}${firstReason ? ` (${firstReason})` : ""}`
      : `meeting ${id}: aligner had no mixed chunk to split`;
  log.info(logLine);
  // Same "diarization labeled" shape as applyDiarization (the metrics read
  // the line): aligned chunks count as their parts, unsplit ones as rows.
  const labeledNow = rows.reduce(
    (a, r) =>
      a +
      (alignedByIdx.has(r.idx)
        ? alignedByIdx.get(r.idx)!.length
        : rowWinner.get(r.id)
          ? 1
          : 0),
    0,
  );
  log.info(
    `meeting ${id}: diarization labeled ${labeledNow}/${
      rows.length - alignedByIdx.size + totalParts
    } system segments`,
  );
}

/**
 * I4b: persist the diarizer turns (the §3.4 measurement reads the table)
 * for an align-plan run — the align pass labels the rows itself, so
 * applyDiarization (which would re-label everything) must not run.
 */
function storeDiarizerTurns(id: string, turns: DiarizerSegment[]): void {
  const db = getDb();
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
      clearTurns.run(id);
      for (let i = 0; i < turns.length; i += 1) {
        const t = turns[i];
        insertTurn.run(
          id,
          i,
          t.speakerId,
          Math.round(t.startTimeSeconds * 1000),
          Math.round(t.endTimeSeconds * 1000),
        );
      }
    });
  } catch (err) {
    log.warn(`meeting ${id}: failed to persist diarizer turns: ${String(err)}`);
  }
}

/**
 * VAD gate: the speech spans of one track, or null on any failure.
 * `detectSpeechSpans` never throws; a bad WAV header only sets the
 * timeout to its floor.
 */
async function speechSpansFor(wavPath: string) {
  let durationMs = 0;
  try {
    durationMs = wavDurationMs(readWavInfo(wavPath));
  } catch {
    // detectSpeechSpans logs the real failure.
  }
  return detectSpeechSpans(wavPath, durationMs, testOverrides.vadDeps);
}

/**
 * Start the auto-run (Enhance, chained into Summarize) after a finished
 * transcript, when the setting is on. Returns true when the workflow run took
 * the job slot. Then the caller must not release it: the run does.
 *
 * A cancel that landed during the diarization pass already passed the check
 * at the top of the job: without this re-read it would be LOST, because the
 * release below clears the cancel flag. Skip the auto-run when the flag is
 * set: the transcription is finished (every chunk persisted), so the
 * transcript stands.
 */
function startAutoRun(id: string): boolean {
  const cancelled = isCancelRequested(id);
  if (cancelled) {
    log.info(
      `meeting ${id}: cancel requested after transcription finished, skipping auto Enhance`,
    );
  }
  // No default LLM: skip the auto-run, as dictation skips cleanup (#229).
  const autoRun = getMeetingEnhanceAutoRunSetting() && !cancelled;
  if (autoRun && !getDefaultModels().llm) {
    log.info(`meeting ${id}: no default LLM, skipping auto Enhance`);
    return false;
  }
  if (!autoRun) return false;
  releaseJob(id);
  const started = startRun(
    { meetingId: id, stages: ["enhance", "summarize"], trigger: "auto" },
    testOverrides.workflowDeps,
  );
  if (started.ok) return true;
  log.warn(`meeting ${id}: auto Enhance did not start (${started.reason})`);
  return false;
}

async function runTranscribeJob(
  id: string,
  audioDir: string,
  speakers: SpeakerSnapshot,
): Promise<void> {
  const db = getDb();
  // Set when the auto-run handoff below hands the slot to a workflow run
  // (specs/meeting-enhance-agentic.md 3.4.2): the outer finally must then
  // leave that run's slot alone. The runner owns it.
  let handedOff = false;
  try {
    // Loaded once per job, not per chunk — vocabulary rarely changes
    // mid-meeting and loadVocabularyTerms() hits the DB.
    const vocabTerms = loadVocabularyTerms();
    // The meeting terms: the owner name, the calendar attendee names and
    // the terms of the free-text context (PR #39), in that order
    // (lib/meetings/bias-terms.ts). They are prepended to this meeting's
    // vocabulary bias (winning the provider caps, 900 chars in
    // particular) and widen this meeting's persist-time leak check, so
    // a prompt echo of the names is still caught. Dictation is untouched.
    // Stored nowhere.
    const contextTerms = meetingBiasTerms(getMeetingRow(id));
    const meetingVocabTerms =
      contextTerms.length > 0
        ? mergeContextVocabTerms(contextTerms, vocabTerms)
        : vocabTerms;
    const deps = await buildTranscriberDeps(
      {
        isDictationActive,
        onChunk: (chunk) => persistChunk(id, chunk, meetingVocabTerms),
        onProgress: (p) => setProgress(id, p),
        shouldStop: () => isCancelRequested(id),
      },
      undefined,
      contextTerms,
    );
    // I4 (specs/meeting-transcription-v2.md §3.4): resolve the config
    // FIRST — a missing model or key fails before the diarizer runs.
    // Stamps provider/model on the row and fails fast before any STT call.
    const config = deps.resolveConfig();
    db.prepare(
      "UPDATE meetings SET stt_provider = ?, stt_model = ? WHERE id = ?",
    ).run(config.providerId, config.modelId, id);
    const nativeWordTimestamps = modelHasNativeWordTimestamps(
      config.providerId,
      config.modelId,
    );
    // I4b (spec §3.6 step 1): the FIRST meeting job starts the automatic
    // aligner download in the background when the active model needs it
    // (models with native word timestamps like Cohere Transcribe 2 skip it).
    if (!nativeWordTimestamps) {
      (testOverrides.startAlignerDownload ?? maybeStartAlignerDownload)();
    }
    // Debug level only (on in a dev server, off in the packaged app), the
    // same as the dictation bias log (transcription-pipeline.ts). The text
    // holds names and vocabulary terms.
    if (config.bias?.kind === "prompt") {
      log.debug(
        `meeting ${id}: ASR bias prompt (${config.bias.text.length} chars): ${config.bias.text}`,
      );
    }

    // Issue #170: repair a system track with a known sample-rate mismatch
    // before the diarizer and the segmenter read system.wav. A failure keeps
    // the track as it was, and the meeting page shows the warning.
    try {
      const repair = repairSystemTrack(audioDir);
      if (repair) {
        log.info(
          `meeting ${id}: repaired the system track (recorded at ${repair.toRate} Hz, read as ${repair.fromRate} Hz; original kept as system.original.wav)`,
        );
      }
    } catch (err) {
      log.warn(
        `meeting ${id}: system track repair failed: ${errorMessage(err)}`,
      );
    }

    // I4: diarize BEFORE transcription, so the system track can be cut at
    // speaker changes. Active only when the setting is on (default-on per
    // Decision 6, owner 2026-10-06) AND system.wav exists — a mic-only
    // meeting has nothing to diarize and skips the phase silently (no
    // "diarizing" phase, no log line). runDiarizer returns null on any
    // expected failure (missing binary/models) and the job keeps the old
    // behavior: no speaker cuts, no labels, never a failed job.
    let diarSegments: DiarizerSegment[] | null = null;
    let diarEmbeddings: Record<string, number[]> = {};
    if (
      getMeetingDiarizationEnabledSetting() &&
      existsSync(join(audioDir, SYSTEM_WAV))
    ) {
      setProgress(id, { done: 0, total: 0, failed: 0, phase: "diarizing" });
      const durationRow = db
        .prepare("SELECT duration_ms FROM meetings WHERE id = ?")
        .get(id) as { duration_ms: number | null } | undefined;
      // Brackets the binary's wall time for the measurement: the
      // "diarization labeled" line comes AFTER transcription in the new
      // order, so the previous-log-line heuristic can't span the binary.
      log.info(
        `meeting ${id}: diarization started (${durationRow?.duration_ms ?? 0} ms audio)`,
      );
      // §3.3 rule for the pre-chunk diarizer wait: yield to live
      // dictation only when the meeting's STT provider shares a local
      // resource with it (local-whisper, or a local-mlx model that differs
      // from the dictation model). Cloud meetings never waited before
      // phase 4 and must not start now.
      const yieldsToDictation =
        config.providerId === WHISPER_PROVIDER_ID ||
        (config.providerId === MLX_ASR_PROVIDER_ID &&
          config.differsFromDictation === true);
      const diarOut = await runDiarizerWithEmbeddings(
        audioDir,
        durationRow?.duration_ms ?? 0,
        testOverrides.diarizeDeps ?? createDefaultDiarizeDeps(),
        yieldsToDictation,
      ).catch((err) => {
        log.warn(
          `meeting ${id}: diarization failed, falling back to no speaker cuts: ${String(err)}`,
        );
        return null;
      });
      diarSegments = diarOut?.segments ?? null;
      diarEmbeddings = diarOut?.embeddings ?? {};
      // Closes the wall-time bracket for the measurement (the "labeled"
      // line comes after transcription and would include the whole STT
      // run). The turn count is not private (speaker ids and times only).
      log.info(
        `meeting ${id}: diarization finished (${diarSegments?.length ?? 0} turns)`,
      );
      // Cancel right after the diarizer (spec §3.4): the expensive
      // on-device step is done — don't spend minutes of STT on a meeting
      // the user already cancelled. Same cancel exit as after
      // transcription: the row lands in 'failed'/"Cancelled by user", no
      // labels, no status flip, no auto Enhance.
      if (isCancelRequested(id)) {
        db.prepare(
          "UPDATE meetings SET status = ?, error = ? WHERE id = ?",
        ).run("failed", "Cancelled by user", id);
        writeTranscriptMarkdown(id, audioDir);
        log.info(
          `meeting ${id}: transcription cancelled by user after the diarization pass`,
        );
        return;
      }
    } else {
      log.info(`meeting ${id}: diarization skipped (setting is off)`);
    }

    // I4b (spec §3.6): the system track is segmented WITHOUT speaker cuts
    // when the aligner will split the mixed chunks; the language is
    // resolved first (it is one gate input) and the plan decided. When the
    // gate falls back (aligner not ready, language missing, ...), the
    // system track is re-segmented WITH the phase 4 cuts — the second
    // read is cheap compared to the STT run. The probe for the language
    // uses the uncut segments (a superset of the cut ones' early span —
    // the same early speech, never cut shorter).
    const micFound = segmentWavFile(join(audioDir, MIC_WAV));
    const systemUncut = segmentWavFile(join(audioDir, SYSTEM_WAV));
    if (!micFound && !systemUncut) {
      throw new Error(`No audio files found in ${audioDir}`);
    }
    let micSegments = micFound ?? [];
    let systemSegments = systemUncut ?? [];

    // VAD gate: Silero VAD speech spans per track, once per job. Runs also
    // when diarization is off. Null (helper or model missing, any failure)
    // keeps the old path. The spans are attached to the segments below,
    // after the final system segmentation.
    const micSpans =
      micSegments.length > 0
        ? await speechSpansFor(join(audioDir, MIC_WAV))
        : null;
    const systemSpans =
      systemSegments.length > 0
        ? await speechSpansFor(join(audioDir, SYSTEM_WAV))
        : null;

    // Phase A2 (specs/meeting-transcription-quality.md §3.2): resolve the
    // meeting-level language once (sticky across re-transcribe via
    // meetings.language) and wrap resolveConfig with the answer rather than
    // widening resolveConfig's signature — the object passed to
    // MeetingTranscriber below is what MeetingTranscriber.run() calls
    // this.deps.resolveConfig() on, so replacing the property here is what
    // makes the wrap take effect.
    const provider = deps.getProvider(config.providerId);
    const resolvedLanguage = provider
      ? await resolveMeetingLanguage({
          meetingId: id,
          audioDir,
          provider,
          config,
          micSegments,
          systemSegments,
          isDictationActive,
        }).catch((err) => {
          log.warn(
            `meeting ${id}: language resolution failed, using unpinned default: ${String(err)}`,
          );
          return config.language;
        })
      : config.language;

    // §3.6 gate: align (uncut segments + aligner split) vs cut (phase 4)
    // vs plain (no turns). The fallback reason is logged once, at info.
    // The gate and the cuts use only the long turns (issue #259).
    const cutTurns = diarSegments ? longTurns(diarSegments) : [];
    const plan = decideAlignPlan({
      hasTurns: cutTurns.length > 0,
      language: resolvedLanguage,
      appleSilicon: testOverrides.appleSilicon ?? isAppleSiliconMac(),
      canRun: testOverrides.canRunMlx ?? canRunMlxAsr(),
      alignerReady: testOverrides.alignerReady ?? isAlignerModelReady(),
      nativeWordTimestamps,
    });
    if (plan.mode === "cut") {
      log.info(`meeting ${id}: speaker alignment fallback: ${plan.reason}`);
      systemSegments =
        segmentWavFile(join(audioDir, SYSTEM_WAV), cutTurns) ?? systemSegments;
    }

    micSegments = attachSpeechSpans(micSegments, micSpans);
    systemSegments = attachSpeechSpans(systemSegments, systemSpans);

    const total = micSegments.length + systemSegments.length;
    setProgress(id, { done: 0, total, failed: 0, phase: "transcribing" });
    const effectiveDeps: TranscriberDeps = {
      ...deps,
      resolveConfig: () => ({ ...config, language: resolvedLanguage }),
    };

    const results = await new MeetingTranscriber(effectiveDeps).run({
      meetingDir: audioDir,
      micSegments,
      systemSegments,
      requestWordTimestamps: plan.mode === "align" && plan.source === "native",
    });

    // Cancellation (T1-1, POST /:id/cancel-transcribe): the transcriber
    // stopped launching new chunks; whatever was in flight has finished and
    // persisted. Keep every written segment — the partial transcript
    // survives — land the row in 'failed' with the canonical cancel error
    // (so Retry failed / Re-transcribe are immediately available), and skip
    // the diarize/enhance passes and the 'transcribed' flip. `results` is
    // holey here (absent slots = chunks that never ran); filter skips the
    // holes, so the log reports completed chunks only. Rare benign race:
    // a cancel landing after the last chunk finished still takes this
    // branch — every chunk persisted, status reads 'failed'/"Cancelled by
    // user", which matches what the user asked for. (A cancel that LANDS
    // later — during the diarization pass below, after this check already
    // passed — is handled at the auto-run handoff: the pass is skipped
    // and the finished transcript stands.)
    if (isCancelRequested(id)) {
      const completed = results.filter((r) => r !== undefined).length;
      db.prepare("UPDATE meetings SET status = ?, error = ? WHERE id = ?").run(
        "failed",
        "Cancelled by user",
        id,
      );
      writeTranscriptMarkdown(id, audioDir);
      log.info(
        `meeting ${id}: transcription cancelled by user after ${completed} of ${results.length} chunks`,
      );
      return;
    }

    // I4/I4b: label the system segments with the turns the diarizer
    // ALREADY produced before segmentation — the binary ran once, never a
    // second time. Still before the status flip and
    // writeTranscriptMarkdown, so the markdown export renders final
    // labels. applyDiarization degrades in-function on a failed write
    // (NULL labels, "Them"); it never fails the job.
    // §3.6: the align plan labels inside runAlignPass (word-midpoint
    // labels, numbered against the same map as the unsplit chunks), so
    // applyDiarization must NOT re-label — it would overwrite the
    // midpoint labels with overlap winners. The turns are stored by the
    // align pass's storeDiarizerTurns (same table, same contract).
    if (plan.mode === "align" && diarSegments !== null) {
      const systemResults = results.filter(
        (r): r is ChunkResult => r !== undefined && r.source === "system",
      );
      await runAlignPass(id, audioDir, systemResults, diarSegments, plan);
      storeDiarizerTurns(id, cutTurns);
      if (Object.keys(diarEmbeddings).length > 0) {
        persistClusterEmbeddings(id, diarSegments, diarEmbeddings);
      }
    } else if (diarSegments !== null) {
      applyDiarization(id, diarSegments, diarEmbeddings);
    }
    // specs/meeting-folder-batch.md 4: the new labels are written. Map the
    // confirmed names of the old run onto them before the status flip.
    restoreSpeakerNames(id, speakers);
    // Layers 1 & 2 (voiceprints + deterministic 1-on-1 calendar match):
    // runs after restoreSpeakerNames so human-confirmed names stay untouched.
    if (diarSegments !== null) {
      try {
        runAutoSpeakerId(db, id);
      } catch (err) {
        log.warn(`meeting ${id}: auto speaker id failed: ${String(err)}`);
      }
    }

    const failed = results.filter((r) => r.status === "failed").length;
    db.prepare("UPDATE meetings SET status = ?, error = ? WHERE id = ?").run(
      "transcribed",
      failed > 0 ? `${failed} of ${results.length} chunks failed` : null,
      id,
    );
    writeTranscriptMarkdown(id, audioDir);
    log.info(
      `meeting ${id}: transcribed ${results.length} chunks (${failed} failed)`,
    );

    // Auto-run: one workflow run (Enhance, chained into Summarize) starts
    // AFTER the status flip, so a long run no longer hides a finished
    // transcript, and the user can cancel it (specs/meeting-enhance-agentic.md
    // 3.4.2, 3.6). Release the transcribe slot and start the run in the same
    // tick with no await in between, so no request can observe the slot free
    // or race the claim. `startRun` claims the slot before its first await.
    //
    // A cancel that landed during the diarization pass above already passed
    // the check at the top of this block: without this re-read it would be
    // LOST, because the release below clears the cancel flag. Skip the
    // auto-run when the flag is set: the transcription is finished (every
    // chunk persisted), so the transcript stands.
    handedOff = startAutoRun(id);
  } catch (err) {
    const message = errorMessage(err);
    log.error(`meeting ${id}: transcription failed: ${message}`);
    try {
      db.prepare("UPDATE meetings SET status = ?, error = ? WHERE id = ?").run(
        "failed",
        message,
        id,
      );
    } catch {
      // DB unavailable — nothing left to record the failure on.
    }
  } finally {
    // Skipped when the slot was handed to the auto-run workflow run, which
    // releases it when it ends (3.4.6).
    if (!handedOff) releaseJob(id);
  }
}

export type { MeetingRow };

const startSchema = z.object({
  id: z.string().min(1).max(128),
  title: z.string().max(512).optional(),
  audio_dir: z.string().max(4096),
  started_at: z.number().int(),
  folder_id: meetingFolderIdSchema.nullable().optional(),
  // The event the app matched at start (specs/calendar-eventkit.md).
  calendar: calendarEventSchema.optional(),
});

const renameSchema = z
  .object({
    title: z.string().trim().min(1).max(512).optional(),
    // Phase A2 (specs/meeting-transcription-quality.md §3.2.5): the
    // language chip's edit. `null` explicitly clears a resolved/user-set
    // language back to "not yet resolved" (falls back to per-chunk auto, or
    // triggers resolution on the next transcribe run).
    language: z.string().trim().min(2).max(8).nullable().optional(),
    // specs/meeting-speaker-naming.md §3.4/§6.4 (2026-08-27 sign-off point
    // 1): free-text context, feeds the naming prompt (§5.2) and the
    // summarize prompt (§9.3). Unlike title, empty string is meaningful
    // (explicitly clear the field) — trimmed but not `min(1)`-constrained.
    context: z.string().trim().max(2000).nullable().optional(),
    // true = the audio retention sweep never deletes this meeting's audio
    // (eval gold meetings). No UI sets it yet.
    retentionExempt: z.boolean().optional(),
  })
  .refine(
    (v) =>
      v.title !== undefined ||
      v.language !== undefined ||
      v.context !== undefined ||
      v.retentionExempt !== undefined,
    { message: "Provide title, language, context, or retentionExempt" },
  );

// specs/meeting-speaker-naming.md §6.2: same partial-update idiom as
// renameSchema — only the fields present in the body change. `null` on
// either field is meaningful (un-name / unmerge), so both stay
// `nullable().optional()` rather than `.optional()` alone.
const speakerPatchSchema = z
  .object({
    displayName: z.string().trim().min(1).max(80).nullable().optional(),
    mergedInto: z.string().trim().min(1).max(16).nullable().optional(),
  })
  .refine((v) => v.displayName !== undefined || v.mergedInto !== undefined, {
    message: "Provide displayName or mergedInto",
  });

// The body of PUT /:id/attendees: names with an optional email.
const attendeesSchema = z.object({
  attendees: z
    .array(
      z.object({
        name: z.string().trim().min(1).max(200),
        email: z.string().trim().max(320).optional(),
      }),
    )
    .max(CALENDAR_MAX_ATTENDEES),
});

// The body of PUT /:id/enhanced-segments. `strict`: a `text` field (the raw
// ASR text) is refused, not ignored.
const enhancedSegmentsSchema = z.object({
  segments: z
    .array(
      z
        .object({
          id: z.string().min(1).max(128),
          enhanced_text: z.string().max(20_000).nullable(),
        })
        .strict(),
    )
    .min(1)
    .max(5000),
});

// The body of PUT /:id/summary. `agent` names the writer (the model column).
const summaryPutSchema = z.object({
  markdown: z.string().trim().min(1).max(200_000),
  summary_json: MeetingSummarySchema,
  agent: z.string().trim().min(1).max(200),
});

const stopSchema = z.object({
  ended_at: z.number().int(),
  duration_ms: z.number().int().min(0),
  // 'recorded' for a clean stop, 'failed' when the recorder aborted.
  status: z.enum(["recorded", "failed"]).default("recorded"),
  error: z.string().max(4096).optional(),
});

/** Why a stage did not start: the HTTP status and the error line of its
 * route. The batch queue counts it as a skipped meeting. */
interface StageRefusal {
  ok: false;
  status: 404 | 409 | 500;
  error: string;
  code?: "no_llm";
}

function refused(
  status: 404 | 409 | 500,
  error: string,
  code?: "no_llm",
): StageRefusal {
  return { ok: false, status, error, ...(code && { code }) };
}

/** The old system segments and speaker rows of a meeting, read before a
 * re-transcribe deletes them (specs/meeting-folder-batch.md 4). */
interface SpeakerSnapshot {
  spans: LabeledSpan[];
  rows: SpeakerRow[];
}

function snapshotSpeakers(id: string): SpeakerSnapshot {
  const db = getDb();
  const spans = (
    db
      .prepare(
        `SELECT start_ms, end_ms, speaker_label FROM meeting_segments
         WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL`,
      )
      .all(id) as unknown as {
      start_ms: number;
      end_ms: number;
      speaker_label: string;
    }[]
  ).map((r) => ({
    startMs: r.start_ms,
    endMs: r.end_ms,
    label: r.speaker_label,
  }));
  const rows = db
    .prepare(
      `SELECT speaker_label, display_name, suggested_name, suggested_evidence,
              suggested_kind, merged_into, confirmed_at, updated_at
       FROM meeting_speakers WHERE meeting_id = ?`,
    )
    .all(id) as unknown as SpeakerRow[];
  return { spans, rows };
}

/** The confirmed names of the rows, sorted, as the JSON of
 * `meetings.speaker_names_lost`, or null when there is none. */
function namesJson(names: string[]): string | null {
  return names.length > 0 ? JSON.stringify(names) : null;
}

/**
 * Give the new speaker labels the names of the old run where the time
 * overlap matches clearly (speaker-carry.ts), and record the names that could
 * not be kept. Runs after the new labels are written and before the status
 * flip, so the auto-run Enhance sees the kept names. Never throws: a failure
 * keeps the "all names lost" value that the start wrote.
 */
function restoreSpeakerNames(id: string, snapshot: SpeakerSnapshot): void {
  if (snapshot.rows.length === 0) return;
  const db = getDb();
  try {
    const newSpans = (
      db
        .prepare(
          `SELECT start_ms, end_ms, speaker_label FROM meeting_segments
           WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL`,
        )
        .all(id) as unknown as {
        start_ms: number;
        end_ms: number;
        speaker_label: string;
      }[]
    ).map((r) => ({
      startMs: r.start_ms,
      endMs: r.end_ms,
      label: r.speaker_label,
    }));
    const map = matchSpeakerLabels(snapshot.spans, newSpans);
    const { rows, lost } = carrySpeakerRows(snapshot.rows, map);
    const insert = db.prepare(
      `INSERT INTO meeting_speakers
         (meeting_id, speaker_label, display_name, suggested_name,
          suggested_evidence, suggested_kind, merged_into, updated_at, confirmed_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    );
    withTransaction(db, () => {
      db.prepare("DELETE FROM meeting_speakers WHERE meeting_id = ?").run(id);
      for (const r of rows) {
        insert.run(
          id,
          r.speaker_label,
          r.display_name,
          r.suggested_name,
          r.suggested_evidence,
          r.suggested_kind,
          r.merged_into,
          r.updated_at,
          r.confirmed_at,
        );
      }
      db.prepare("UPDATE meetings SET speaker_names_lost = ? WHERE id = ?").run(
        namesJson(lost),
        id,
      );
    });
    // Counts only: the names stay out of the log.
    log.info(
      `meeting ${id}: speaker rows kept ${rows.length} of ${snapshot.rows.length}, names not kept: ${lost.length}`,
    );
  } catch (err) {
    log.warn(`meeting ${id}: speaker names not restored: ${errorMessage(err)}`);
  }
}

/**
 * Start a full (re-)transcription with the guards of POST /:id/transcribe.
 * The route and the batch queue use it.
 */
function startTranscribe(id: string): { ok: true } | StageRefusal {
  const db = getDb();
  const row = getMeetingRow(id);
  if (!row) return refused(404, "Not found");
  if (row.status === "recording") {
    return refused(409, "Meeting is still recording");
  }
  if (hasJob(id)) return refused(409, runningJobMessage(getJobKind(id)));
  if (!row.audio_dir) return refused(409, "Meeting has no audio directory");
  // specs/meeting-folder-batch.md 4: read the old labels and names before
  // the deletes below. Until the new run maps them back, every confirmed
  // name counts as not kept: a crash, a cancel or a failure leaves it so,
  // and the meeting page says which names to set again.
  const speakers = snapshotSpeakers(id);
  const confirmed = [
    ...new Set(
      speakers.rows.flatMap((r) => (r.display_name ? [r.display_name] : [])),
    ),
  ].sort();
  db.prepare(
    `UPDATE meetings SET status = 'transcribing', error = NULL,
       enhanced_at = NULL, transcript_source = NULL,
       speaker_names_lost = ? WHERE id = ?`,
  ).run(namesJson(confirmed), id);
  // A re-run replaces the previous transcript wholesale.
  db.prepare("DELETE FROM meeting_segments WHERE meeting_id = ?").run(id);
  // specs/meeting-speaker-naming.md §6.3: fresh segment ids and (if
  // diarization runs again) a fresh clustering means label "3" from the
  // old run has no guaranteed relationship to label "3" from the new one
  // — a stale name/merge mapping would silently misattribute a confirmed
  // name to a different, unrelated voice. restoreSpeakerNames maps the
  // names back by time overlap when the new labels are written.
  db.prepare("DELETE FROM meeting_speakers WHERE meeting_id = ?").run(id);
  // Phase 4 (specs/meeting-transcription-v2.md §3.4): the old run's
  // diarizer turns go with the old segments — the new run re-diarizes
  // and re-writes them (or the measurement sees none, not stale ones).
  db.prepare("DELETE FROM meeting_diarizer_turns WHERE meeting_id = ?").run(id);
  claimJob(id, "transcribe", { done: 0, total: 0, failed: 0 });
  void runTranscribeJob(id, row.audio_dir, speakers);
  return { ok: true };
}

/**
 * Start Summarize, or Enhance chained into Summarize, with the guards of
 * POST /:id/summarize and /:id/enhance. The routes and the batch queue use
 * it. `startRun` claims the job slot before its first await.
 */
function startLlmStage(
  id: string,
  stage: "summarize" | "enhance",
): { ok: true; runId: string } | StageRefusal {
  const row = getMeetingRow(id);
  if (!row) return refused(404, "Not found");
  if (row.status !== "transcribed" && row.status !== "summarized") {
    return refused(409, `Meeting has no transcript to ${stage}`);
  }
  // The shared job registry that /transcribe, /retry-failed and /diarize
  // check: an Enhance run reading meeting_segments mid-write from a running
  // transcribe job would see a half-written transcript.
  if (hasJob(id)) {
    return refused(
      409,
      stage === "summarize"
        ? "A job is already running"
        : runningJobMessage(getJobKind(id)),
    );
  }
  if (loadMergedTranscript(id, row.audio_dir).length === 0) {
    return refused(409, "Transcript is empty");
  }
  if (!getDefaultModels().llm) {
    return refused(
      409,
      "No AI model is set up. Add one in Settings > Models.",
      "no_llm",
    );
  }
  const started = startRun(
    {
      meetingId: id,
      stages: stage === "enhance" ? ["enhance", "summarize"] : ["summarize"],
      trigger: "button",
    },
    testOverrides.workflowDeps,
  );
  if (!started.ok) {
    if (started.reason === "job_running") {
      return refused(409, runningJobMessage(getJobKind(id)));
    }
    if (started.reason === "no_meeting") return refused(404, "Not found");
    return refused(500, "The run could not be started");
  }
  return { ok: true, runId: started.runId };
}

/**
 * Start a workflow run for a button click and answer 202 with the run id
 * (specs/meeting-enhance-agentic.md 3.4.2). The route made its guards before.
 * `startRun` claims the job slot before its first await.
 */
function startRunResponse(
  c: Context,
  id: string,
  stage: "summarize" | "enhance",
) {
  const started = startLlmStage(id, stage);
  if (!started.ok) {
    return c.json(
      { error: started.error, ...(started.code && { code: started.code }) },
      started.status,
    );
  }
  return c.json(
    { ok: true, id, runId: started.runId } satisfies StartRunResponse,
    202,
  );
}

/**
 * How a stage that the batch started did, once its job released the slot.
 * Summarize and Enhance: the status of the run row. Transcribe: the meeting
 * still needs the stage when the transcription failed or kept failed chunks.
 */
function stageOutcome(
  id: string,
  stage: MeetingStage,
  runId?: string,
): StageOutcome {
  if (stage === "transcribe") {
    if (!needsStage(id, "transcribe")) return "ok";
    const status = getMeetingRow(id)?.status;
    return status === "transcribed" || status === "summarized"
      ? "partial"
      : "failed";
  }
  const run = runId ? createRunAdmin(getDb()).getRun(runId) : null;
  switch (run?.status) {
    case "succeeded":
      return "ok";
    case "partial":
      return "partial";
    case "cancelled":
      return "cancelled";
    default:
      return "failed";
  }
}

/** The failure kind of the first failed step of a run, else of the run. */
function stageFailureKind(
  _id: string,
  stage: MeetingStage,
  runId?: string,
): string | null {
  if (stage === "transcribe" || !runId) return null;
  const db = getDb();
  const step = db
    .prepare(
      `SELECT error_kind FROM llm_run_steps
        WHERE run_id = ? AND status = 'failed' AND error_kind IS NOT NULL
        ORDER BY seq LIMIT 1`,
    )
    .get(runId) as { error_kind: string } | undefined;
  return (
    step?.error_kind ?? createRunAdmin(db).getRun(runId)?.errorKind ?? null
  );
}

/** The dependencies of a Generate title call, with the test seam. */
function titleDeps(): GenerateTitleDeps {
  const t = getWorkflowTestDeps();
  return {
    db: getDb(),
    callStructured: t?.callStructured ?? callStructured,
    sleep: t?.sleep ?? realSleep,
    now: t?.now ?? Date.now,
    ...(t?.createModel ? { createModel: t.createModel } : {}),
  };
}

/** The Generate title calls of the batch, so a batch cancel can stop one. */
const titleBatchCalls = new Map<string, AbortController>();

/**
 * One Generate titles item of the batch. It holds no job slot: a title call
 * is short and writes only over a `default` or `file` title (decision 9).
 */
function startTitleItem(id: string): {
  ok: true;
  done: Promise<DirectOutcome>;
} {
  const controller = new AbortController();
  titleBatchCalls.set(id, controller);
  const done = generateMeetingTitle(id, titleDeps(), {
    force: false,
    startedBy: "button",
    signal: controller.signal,
  })
    .then(
      (r): DirectOutcome =>
        r.status === "ok"
          ? { outcome: "ok", failureKind: null }
          : // The title changed or the summary went away after the check.
            { outcome: "failed", failureKind: null },
    )
    .catch(
      (err: unknown): DirectOutcome =>
        controller.signal.aborted
          ? { outcome: "cancelled", failureKind: null }
          : {
              outcome: "failed",
              failureKind: err instanceof GatewayError ? err.kind : null,
            },
    )
    .finally(() => titleBatchCalls.delete(id));
  return { ok: true, done };
}

/**
 * The batch queue (specs/meeting-folder-batch.md 3). One per process, in
 * memory only. It starts each stage with the same function as the route.
 */
const batchQueue = createBatchQueue({
  start: (id, stage) =>
    stage === "transcribe"
      ? startTranscribe(id)
      : stage === "title"
        ? startTitleItem(id)
        : startLlmStage(id, stage),
  waitForEnd: waitForRelease,
  cancel: (id) => {
    titleBatchCalls.get(id)?.abort();
    requestCancel(id);
  },
  outcome: stageOutcome,
  failureKind: stageFailureKind,
  needsStage,
  stageBlock,
  runningTranscription: () =>
    listJobs().find((j) => j.kind === "transcribe" || j.kind === "retry-failed")
      ?.id ?? null,
  title: (id) => getMeetingRow(id)?.title ?? null,
});

/** Test seam: wait until the batch queue is empty. */
export function __batchQueueIdle(): Promise<void> {
  return batchQueue.idle();
}

function invalidBatchRequest(result: { success: boolean }, c: Context) {
  if (!result.success) {
    return c.json(
      meetingBatchErrorSchema.parse({
        error: "Invalid request",
        code: "invalid_request",
      }),
      400,
    );
  }
  return undefined;
}

const meetings = new Hono()
  .route("/folders", meetingFolders)
  .route("/folders", meetingFolderSuggest)
  .route("/folders", meetingFolderOverview)
  .route("/folders", meetingFolderStanding)
  .route("/tags", meetingTagList)
  .route("/", meetingMoves)
  .route("/", meetingTagEdit)
  .get("/", zValidator("query", meetingFolderFilterSchema), (c) => {
    const db = getDb();
    const { folder_id, limit = 200, offset = 0 } = c.req.valid("query");
    // A parent folder lists the meetings of its children too.
    const where =
      folder_id === undefined
        ? ""
        : folder_id === "none"
          ? "WHERE folder_id IS NULL"
          : "WHERE folder_id IN (SELECT value FROM json_each(?))";
    const params =
      folder_id !== undefined && folder_id !== "none"
        ? [JSON.stringify(folderScopeIds(db, folder_id))]
        : [];
    const rows = db
      .prepare(
        `SELECT * FROM meetings ${where} ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?`,
      )
      .all(...params, limit, offset) as unknown as MeetingRow[];
    const { n: total } = db
      .prepare(`SELECT COUNT(*) AS n FROM meetings ${where}`)
      .get(...params) as { n: number };
    return c.json(
      meetingListResponseSchema.parse({
        // A short form of the running job, so a list row can show it.
        items: rows.map((row) => {
          const job = getJob(row.id);
          return {
            ...omitCalendarColumns(row),
            display_status: meetingDisplayStatus(row),
            tags: getMeetingTags(row.id),
            job: job && {
              kind: job.kind,
              phase: job.phase,
              done: job.done,
              total: job.total,
              queued: job.queued ?? null,
            },
          };
        }),
        total,
      }),
    );
  })
  // The batch queue (specs/meeting-folder-batch.md 3). Registered before
  // "/:id" so "batch" is not read as a meeting id.
  .get("/batch", (c) =>
    c.json(meetingBatchStateSchema.parse(batchQueue.state())),
  )
  .post(
    "/batch",
    zValidator("json", startMeetingBatchSchema, invalidBatchRequest),
    (c) => {
      const input = c.req.valid("json");
      if ("folder_id" in input) {
        if (!meetingFolderExists(input.folder_id)) {
          return c.json(
            meetingBatchErrorSchema.parse({
              error: "Folder not found",
              code: "folder_not_found",
            }),
            404,
          );
        }
        const ids = folderMeetingsNeeding(input.folder_id, input.stage);
        return c.json(batchQueue.enqueue(ids, input.stage, true), 202);
      }
      // An explicit selection is a re-run, except Generate titles: it fills
      // only an empty or file-name title (owner decision 9).
      return c.json(
        batchQueue.enqueue(
          input.meeting_ids,
          input.stage,
          input.stage === "title",
        ),
        202,
      );
    },
  )
  // Drop the waiting items. The running item stops through the normal
  // cancel of its job (POST /:id/cancel-transcribe).
  .post("/batch/cancel", (c) => c.json(batchQueue.cancel()))
  // Boot-time orphan sweep: rows a crash/force-quit left in 'recording'
  // (recorder died mid-session) or 'transcribing' (the in-process server
  // died mid-job — the job is gone with it). The Electron sweep branches on
  // `status`: 'recording' → /:id/interrupted (recorder semantics: finalize
  // WAV headers, keep the row recoverable), 'transcribing' →
  // /:id/transcribe-interrupted (the partial transcript survives but the
  // job can never resume — terminal 'failed' with a named cause).
  // Registered before "/:id" so "orphans" isn't swallowed by the id matcher.
  .get("/orphans", (c) => {
    const db = getDb();
    const rows = db
      .prepare(
        "SELECT * FROM meetings WHERE status IN ('recording', 'transcribing')",
      )
      .all() as unknown as MeetingRow[];
    // A meeting whose job is alive in *this* server process is not an
    // orphan, whatever its status column reads: the Electron boot sweep
    // (3s after launch) must not kill a live — or cancelling/winding-down —
    // job just because a client was still booting when the job started
    // (found by the renderer e2e: import → auto-transcribe raced the sweep
    // and the row flipped to "Interrupted" seconds before "Cancelled by
    // user" landed, stranding the renderer's poll on the wrong terminal
    // state). After a real quit/crash the job's process is gone, its
    // job-registry entry went with it, and the row sweeps exactly as before.
    const items = rows.filter((row) => !hasJob(row.id));
    return c.json({ items });
  })
  // Diarization model readiness (spec §8) — global, not per-meeting.
  // Registered before "/:id" for the same reason as "/orphans" above: a
  // literal segment must be matched before the ":id" param swallows it.
  // Models are pre-bundled (spec §4, amended 2026-08-25) — a plain probe,
  // no download orchestration or progress polling left here.
  .get("/diarization/status", async (c) => {
    const enabled = getMeetingDiarizationEnabledSetting();
    const { status, error } = await probeDiarizationModels();
    return c.json({ enabled, status, error });
  })
  .post("/start", zValidator("json", startSchema), (c) => {
    const {
      id,
      title,
      audio_dir,
      started_at,
      calendar,
      folder_id = null,
    } = c.req.valid("json");
    const db = getDb();
    if (!meetingFolderExists(folder_id)) {
      return c.json(
        meetingFolderErrorSchema.parse({
          error: "Folder not found",
          code: "folder_not_found",
        }),
        404,
      );
    }
    // An empty title takes the event title (owner decision 3).
    const finalTitle = title?.trim() ? title : calendar?.title.trim() || null;
    const titleSource: MeetingTitleSource = title?.trim()
      ? "user"
      : finalTitle
        ? "calendar"
        : "default";
    db.prepare(
      `INSERT INTO meetings (id, title, title_source, started_at, status,
         audio_dir, created_at, calendar_event_id, calendar_title,
         calendar_start, calendar_end, calendar_url, calendar_attendees,
         folder_id)
       VALUES (?, ?, ?, ?, 'recording', ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      id,
      finalTitle,
      titleSource,
      started_at,
      audio_dir,
      Date.now(),
      ...calendarColumnValues(calendar ?? null),
      folder_id,
    );
    // Live transcript (issue #375): a no-op while the setting is off.
    void startLive(id, audio_dir);
    return c.json(
      meetingStartResponseSchema.parse({ ok: true, id, folder_id }),
    );
  })
  // Pause or resume a running recording. The recorder owns the audio. This
  // flag only tells the live loop to read no audio while the recorder is
  // paused. The row status stays 'recording'.
  .put(
    "/:id/paused",
    zValidator("json", z.object({ paused: z.boolean() })),
    (c) => {
      const id = c.req.param("id");
      const { paused } = c.req.valid("json");
      const row = getDb()
        .prepare("SELECT status FROM meetings WHERE id = ?")
        .get(id) as { status: string } | undefined;
      if (!row || row.status !== "recording") {
        return c.json({ error: "Not found" }, 404);
      }
      setRecordingPaused(id, paused);
      return c.json({ ok: true, paused });
    },
  )
  // Live transcript of a running recording (issue #375). Poll it every second.
  // "off" covers the flag off, no recording and an unknown meeting.
  // `paused`: the user paused the recording; the loop reads no audio then.
  .get("/:id/live", (c) => {
    const id = c.req.param("id");
    const live = getLive(id);
    if (!live) {
      return c.json({ status: "off" as const, lines: [], skippedTicks: 0 });
    }
    return c.json({ ...live, paused: isRecordingPaused(id) });
  })
  // Link or change the calendar event of a meeting. The event title wins
  // over a file-name title and an AI title (issue #445). A title the user
  // typed stays. An empty title, or the previous event's title, always
  // follows the new event.
  .put("/:id/calendar", zValidator("json", calendarEventSchema), (c) => {
    const id = c.req.param("id");
    const event = c.req.valid("json");
    const row = getMeetingRow(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    const inherited = !row.title?.trim() || row.title === row.calendar_title;
    const replace =
      inherited || (row.title_source !== "user" && event.title.trim() !== "");
    const title = replace ? event.title.trim() || null : row.title;
    const titleSource = replace
      ? title
        ? "calendar"
        : "default"
      : row.title_source;
    getDb()
      .prepare(
        `UPDATE meetings SET title = ?, title_source = ?, calendar_event_id = ?,
           calendar_title = ?, calendar_start = ?, calendar_end = ?,
           calendar_url = ?, calendar_attendees = ?
         WHERE id = ?`,
      )
      .run(title, titleSource, ...calendarColumnValues(event), id);
    notifyMeetingChanged(id);
    return c.json({ ok: true, title });
  })
  // Unlink. A title that only came from the event goes back to empty. A
  // title the user typed stays.
  .delete("/:id/calendar", (c) => {
    const id = c.req.param("id");
    const row = getMeetingRow(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    const fromEvent =
      row.title_source === "calendar" ||
      (row.calendar_title !== null && row.title === row.calendar_title);
    const title = fromEvent ? null : row.title;
    getDb()
      .prepare(
        `UPDATE meetings SET title = ?, title_source = ?, calendar_event_id = NULL,
           calendar_title = NULL, calendar_start = NULL, calendar_end = NULL,
           calendar_url = NULL, calendar_attendees = NULL
         WHERE id = ?`,
      )
      .run(title, fromEvent ? "default" : row.title_source, id);
    notifyMeetingChanged(id);
    return c.json({ ok: true, title });
  })
  // Set the attendees by hand, with no calendar event (specs/mcp.md 4.3).
  // The value has the shape of the calendar attendees. The linked event, if
  // any, stays linked. Speaker naming and the bias terms read the names.
  .put("/:id/attendees", zValidator("json", attendeesSchema), (c) => {
    const id = c.req.param("id");
    if (!getMeetingRow(id)) return c.json({ error: "Not found" }, 404);
    if (hasJob(id)) {
      return c.json({ error: runningJobMessage(getJobKind(id)) }, 409);
    }
    const attendees = c.req.valid("json").attendees.map((a) => ({
      name: a.name,
      email: a.email ?? "",
      isOrganizer: false,
    }));
    getDb()
      .prepare("UPDATE meetings SET calendar_attendees = ? WHERE id = ?")
      .run(attendees.length > 0 ? JSON.stringify(attendees) : null, id);
    notifyMeetingChanged(id);
    return c.json({ ok: true, attendees });
  })
  // Write the enhanced text of segments (specs/mcp.md 4.3). The raw ASR
  // `text` stays read-only: the schema refuses any other field. null or an
  // empty text removes the enhanced text of that segment.
  .put(
    "/:id/enhanced-segments",
    zValidator("json", enhancedSegmentsSchema),
    (c) => {
      const id = c.req.param("id");
      const row = getMeetingRow(id);
      if (!row) return c.json({ error: "Not found" }, 404);
      if (hasJob(id)) {
        return c.json({ error: runningJobMessage(getJobKind(id)) }, 409);
      }
      const db = getDb();
      const known = new Set(
        (
          db
            .prepare("SELECT id FROM meeting_segments WHERE meeting_id = ?")
            .all(id) as { id: string }[]
        ).map((r) => r.id),
      );
      const { segments } = c.req.valid("json");
      const unknown = segments.find((s) => !known.has(s.id));
      if (unknown) {
        return c.json(
          { error: `Segment ${unknown.id} is not in this meeting` },
          400,
        );
      }
      withTransaction(db, () => {
        const update = db.prepare(
          "UPDATE meeting_segments SET enhanced_text = ? WHERE id = ? AND meeting_id = ?",
        );
        for (const s of segments) {
          update.run(s.enhanced_text?.trim() || null, s.id, id);
        }
      });
      // The export files follow the DB (writeTranscriptMarkdown never throws).
      if (row.audio_dir) writeTranscriptMarkdown(id, row.audio_dir);
      else notifyMeetingChanged(id);
      return c.json({
        ok: true,
        updated: segments.length,
        markdown_path: row.audio_dir
          ? join(row.audio_dir, "transcript-enhanced.md")
          : null,
      });
    },
  )
  // Replace the summary (specs/mcp.md 4.3). The old summary goes to the
  // versions list. The provider is "agent" and the model is the agent name.
  .put("/:id/summary", zValidator("json", summaryPutSchema), (c) => {
    const id = c.req.param("id");
    const row = getMeetingRow(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    if (hasJob(id)) {
      return c.json({ error: runningJobMessage(getJobKind(id)) }, 409);
    }
    if (row.status === "recording") {
      return c.json({ error: "The meeting is still recording" }, 409);
    }
    const body = c.req.valid("json");
    const createdAt = Date.now();
    withTransaction(getDb(), () =>
      saveMeetingSummary(getDb(), id, {
        markdown: body.markdown,
        summaryJson: JSON.stringify(body.summary_json),
        llmProvider: "agent",
        llmModel: body.agent,
        inputTokens: null,
        outputTokens: null,
        costUsd: null,
        partial: false,
        createdAt,
      }),
    );
    // The same follow-ups as the workflow save node (SW3).
    notifyMeetingChanged(id);
    kickLedgerBackfill();
    scheduleFolderCuration(row.folder_id);
    return c.json({ ok: true, created_at: createdAt });
  })
  // Rename a meeting and/or set its transcription language (Phase A2's
  // editable language chip). Runs whichever UPDATEs the body actually
  // supplied — re-transcribe/retry-failed always read whatever is
  // currently stored, so a language edit takes effect on the next run with
  // no other wiring.
  .patch("/:id", zValidator("json", renameSchema), (c) => {
    const id = c.req.param("id");
    const { title, language, context, retentionExempt } = c.req.valid("json");
    const db = getDb();
    const sets: string[] = [];
    const values: (string | number | null)[] = [];
    if (title !== undefined) {
      // A typed title is the user's: the auto title never writes over it.
      sets.push("title = ?", "title_source = 'user'");
      values.push(title);
    }
    if (language !== undefined) {
      sets.push("language = ?");
      values.push(language);
    }
    if (context !== undefined) {
      sets.push("context = ?");
      values.push(context);
    }
    if (retentionExempt !== undefined) {
      sets.push("retention_exempt = ?");
      values.push(retentionExempt ? 1 : 0);
    }
    const result = db
      .prepare(`UPDATE meetings SET ${sets.join(", ")} WHERE id = ?`)
      .run(...values, id);
    if (result.changes === 0) return c.json({ error: "Not found" }, 404);
    // The title is in the meta chunk of the search index (spec 4.6).
    if (title !== undefined) notifyMeetingChanged(id);
    return c.json({ ok: true, title, language, context, retentionExempt });
  })
  .post("/:id/stop", zValidator("json", stopSchema), async (c) => {
    const id = c.req.param("id");
    const { ended_at, duration_ms, status, error } = c.req.valid("json");
    // Wait for the live loop: the next pass needs the one ASR worker. The
    // live text is never saved as the transcript (specs/live-chat.md 8): a
    // saved meeting gets the full pass.
    await stopLive(id);
    const db = getDb();
    const result = db
      .prepare(
        `UPDATE meetings
         SET ended_at = ?, duration_ms = ?, status = ?, error = ?
         WHERE id = ?`,
      )
      .run(ended_at, duration_ms, status, error ?? null, id);
    if (result.changes === 0) return c.json({ error: "Not found" }, 404);
    // A saved meeting always gets the full pass (specs/live-chat.md 8). Queue
    // it on the batch queue, which waits for a running transcription and holds
    // the one-job rule. A failed stop has no usable audio and queues nothing.
    // Enhance and Summarize follow through startAutoRun, as for a click on
    // "Transcribe".
    if (status === "recorded") batchQueue.enqueue([id], "transcribe", true);
    return c.json({ ok: true });
  })
  // Orphan repair: mark a stuck 'recording' row 'interrupted' after the
  // recorder has finalized its WAV headers from the on-disk file sizes.
  .post(
    "/:id/interrupted",
    zValidator(
      "json",
      z.object({ duration_ms: z.number().int().min(0).optional() }),
    ),
    async (c) => {
      const id = c.req.param("id");
      const { duration_ms } = c.req.valid("json");
      await stopLive(id);
      const db = getDb();
      const result = db
        .prepare(
          `UPDATE meetings
           SET status = 'interrupted',
               duration_ms = COALESCE(?, duration_ms)
           WHERE id = ? AND status = 'recording'`,
        )
        .run(duration_ms ?? null, id);
      if (result.changes === 0) return c.json({ error: "Not found" }, 404);
      return c.json({ ok: true });
    },
  )
  // Orphan repair for transcription jobs (T1-1 boot recovery): a quit or
  // crash mid-job leaves the row 'transcribing' forever — the job lived in
  // the process that died and nothing will ever flip the status. Boot
  // sweep marks it 'failed' with a named cause; the segments already
  // written survive (the partial transcript stays readable/retryable).
  // Deliberately NOT the 'interrupted' status — that means the *recorder*
  // was interrupted and carries recorder semantics (WAV finalization,
  // duration repair, recoverable-to-recorded). Strict transition guard:
  // only valid from 'transcribing', mirroring /:id/interrupted's
  // WHERE-status guard (0 changes → 404 covers unknown ids too).
  .post("/:id/transcribe-interrupted", (c) => {
    const id = c.req.param("id");
    const db = getDb();
    const result = db
      .prepare(
        `UPDATE meetings
         SET status = 'failed', error = 'Interrupted — app quit during transcription'
         WHERE id = ? AND status = 'transcribing'`,
      )
      .run(id);
    if (result.changes === 0) return c.json({ error: "Not found" }, 404);
    return c.json({ ok: true });
  })
  // Kick the async transcription job: 202 immediately, poll GET /:id.
  .post("/:id/transcribe", (c) => {
    const id = c.req.param("id");
    const started = startTranscribe(id);
    if (!started.ok) return c.json({ error: started.error }, started.status);
    return c.json({ ok: true, id }, 202);
  })
  // Cancel a running transcription job (T1-1). Asks the job to stop via a
  // per-meeting cancellation flag polled between chunk tasks; chunks already
  // in flight (≤2, or 1 for whisper-local) are allowed to finish, every
  // segment already written survives, and the row lands in 'failed' with
  // error "Cancelled by user" once the job winds down. The 202 returns
  // immediately — poll GET /:id for the terminal state, same contract as
  // POST /:id/transcribe. Idempotent while winding down: a second cancel
  // before the slot is freed is an acknowledged no-op (202); after the job
  // finished (slot freed) it's a 409 like any cancel with no active job.
  .post("/:id/cancel-transcribe", (c) => {
    const id = c.req.param("id");
    const db = getDb();
    const row = db.prepare("SELECT id FROM meetings WHERE id = ?").get(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    // A diarize pass holds the slot without being cancellable — it's a
    // bounded in-request local-model run, not a chunked STT job. The
    // enhance passes (the in-request /enhance and the auto-run job behind
    // the status flip, specs/meeting-transcription-v2.md §3.2) ARE
    // cancellable: both poll this same flag between chunks via their
    // `shouldStop` seam, and finished chunks survive a cancel.
    if (!requestCancel(id)) {
      return c.json({ error: "No transcription job is running" }, 409);
    }
    return c.json({ ok: true, id }, 202);
  })
  // Re-transcribe only the chunks a previous run marked failed.
  .post("/:id/retry-failed", async (c) => {
    const id = c.req.param("id");
    const db = getDb();
    const row = getMeetingRow(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    if (hasJob(id)) {
      return c.json({ error: runningJobMessage(getJobKind(id)) }, 409);
    }
    if (!row.audio_dir) {
      return c.json({ error: "Meeting has no audio directory" }, 409);
    }
    const failedRows = db
      .prepare(
        `SELECT source, start_ms, end_ms, text, status FROM meeting_segments
         WHERE meeting_id = ? AND status = 'failed' ORDER BY idx`,
      )
      .all(id) as unknown as SegmentRow[];
    if (failedRows.length === 0) return c.json({ ok: true, retried: 0 });

    const audioDir = row.audio_dir;
    const toSegments = (source: "mic" | "system") =>
      failedRows
        .filter((r) => r.source === source)
        .map((r) => ({ startMs: r.start_ms, endMs: r.end_ms }));
    const update = db.prepare(
      `UPDATE meeting_segments SET text = ?, status = ?
       WHERE meeting_id = ? AND source = ? AND start_ms = ? AND end_ms = ?`,
    );
    const vocabTerms = loadVocabularyTerms();
    // The retry runs with the same meeting terms as the main job (bias +
    // leak check) — the row is already loaded here.
    const contextTerms = meetingBiasTerms(row);
    const meetingVocabTerms =
      contextTerms.length > 0
        ? mergeContextVocabTerms(contextTerms, vocabTerms)
        : vocabTerms;
    // Claim the concurrency slot (kind: retry-failed) so /transcribe,
    // /diarize, /enhance and a second /retry-failed can't race this run —
    // and so POST /:id/cancel-transcribe can cancel it. Same claim-before-
    // await reasoning as /diarize below: every early return and the catch
    // are covered by the try/finally.
    claimJob(id, "retry-failed", {
      done: 0,
      total: failedRows.length,
      failed: 0,
    });
    try {
      // I3 (specs/meeting-transcription-v2.md §3.3): retry-failed resolves
      // the model from the row's own stamp, so a retry uses the model the
      // failed chunks ran with — not whatever the default (or the meeting
      // model setting) is now. Migration 36 left old stamps behind (a gone
      // "omlx" provider, old "openai" override pairs), so the stamp is
      // trusted only while its provider still exists AND its
      // (provider, model) pair is still configured. Otherwise the normal
      // resolution (setting, then default voice) runs.
      const stamp =
        row.stt_provider &&
        row.stt_model &&
        getProvider(row.stt_provider) &&
        db
          .prepare(
            "SELECT 1 FROM model_configs WHERE provider = ? AND model_id = ?",
          )
          .get(row.stt_provider, row.stt_model)
          ? { provider: row.stt_provider, modelId: row.stt_model }
          : undefined;
      const baseDeps = await buildTranscriberDeps(
        {
          isDictationActive,
          shouldStop: () => isCancelRequested(id),
          // Chunk idx here is positional within the retry batch, so key the
          // update on (source, start, end) — stable across runs. Phase A1
          // leak check applies here too, via the same shared helper
          // persistChunk uses, so a leak surfacing on a retry is caught
          // exactly as it would be on the original pass.
          onChunk: (chunk) => {
            const { text, status } = leakCheckedTextAndStatus(
              chunk,
              meetingVocabTerms,
            );
            update.run(
              text,
              status,
              id,
              chunk.source,
              chunk.startMs,
              chunk.endMs,
            );
          },
          onProgress: (p) => setProgress(id, p),
        },
        stamp,
        contextTerms,
      );
      // Phase A2: reuse the meeting's already-resolved language with no
      // re-probe — retrying a handful of failed chunks doesn't warrant a
      // fresh language decision.
      const deps: TranscriberDeps = row.language
        ? {
            ...baseDeps,
            resolveConfig: () => ({
              ...baseDeps.resolveConfig(),
              language: row.language as string,
            }),
          }
        : baseDeps;
      const results = await new MeetingTranscriber(deps).run({
        meetingDir: audioDir,
        micSegments: toSegments("mic"),
        systemSegments: toSegments("system"),
        // Phase 3a (specs/meeting-transcription-v2.md §3.1): retry-failed
        // runs without lanes (old pool) — and, with it, without the
        // context and overlap phases that build on lanes.
        lanes: false,
      });
      // Cancelled mid-retry (T1-1): chunks already retried keep their new
      // text (persisted inline by onChunk above), the rest stay 'failed' —
      // the meeting row itself is untouched (retry-failed never owns
      // meetings.status; it stays whatever it was, typically 'transcribed'
      // with the previous run's error still readable).
      if (isCancelRequested(id)) {
        const completed = results.filter((r) => r !== undefined).length;
        log.info(
          `meeting ${id}: retry-failed cancelled by user after ${completed} of ${results.length} chunks`,
        );
        // Chunks retried before the cancel changed rendered text — refresh
        // transcript.md so the export never drifts from the DB (same
        // contract as every other segment-writing route).
        writeTranscriptMarkdown(id, audioDir);
        return c.json({ ok: true, cancelled: true, retried: completed });
      }
      const stillFailed = results.filter((r) => r.status === "failed").length;
      db.prepare("UPDATE meetings SET error = ? WHERE id = ?").run(
        stillFailed > 0 ? `${stillFailed} chunks failed` : null,
        id,
      );
      writeTranscriptMarkdown(id, audioDir);
      return c.json({ ok: true, retried: results.length, failed: stillFailed });
    } catch (err) {
      const message = errorMessage(err);
      return c.json({ error: message }, 500);
    } finally {
      releaseJob(id);
    }
  })
  // Standalone speaker-identification action: re-runs only the diarization
  // pass (no Whisper re-run) over a meeting's already-persisted system-
  // channel segments. Explicit user action — ignores the global
  // meeting_diarization_enabled flag entirely (that flag only gates the
  // automatic pass inside runTranscribeJob above). Runs in-request, like
  // /summarize and /retry-failed: one bounded local model pass, not a
  // multi-chunk STT job that needs progress polling.
  .post("/:id/diarize", async (c) => {
    const id = c.req.param("id");
    const db = getDb();
    const row = getMeetingRow(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    if (row.status !== "transcribed" && row.status !== "summarized") {
      return c.json({ error: "Meeting has no transcript to diarize" }, 409);
    }
    // Reuse the transcription-job guard (spec §11's concurrency reasoning
    // extends here: the diarizer targets the same on-device ANE resource a
    // running transcribe job's whisper-local pass may also be using) —
    // same registry /transcribe and /retry-failed already check. Redundant with
    // but cheap alongside the status check above: a meeting can only reach
    // 'transcribing' status while the job registry already holds its id (set by
    // /transcribe before the status flip), so this registry check is the one
    // guard that actually fires; status is filtered to
    // transcribed/summarized above regardless.
    if (hasJob(id)) {
      return c.json({ error: runningJobMessage(getJobKind(id)) }, 409);
    }
    if (!row.audio_dir) {
      return c.json({ error: "Meeting has no audio directory" }, 409);
    }
    const wavPath = join(row.audio_dir, SYSTEM_WAV);
    if (!existsSync(wavPath)) {
      return c.json({ error: "System audio is no longer on disk" }, 409);
    }

    const audioDir = row.audio_dir;
    const deps = testOverrides.diarizeDeps ?? createDefaultDiarizeDeps();

    // Claim the concurrency slot *before* the pre-flight probe, not after.
    // probeDiarizationModels awaits a real spawn (up to PROBE_TIMEOUT_MS).
    // A /transcribe call or a second /diarize call can arrive in that window.
    // Without the claim, the new call sees hasJob(id) === false and races
    // this pass. Its runDiarizationPass then BEGINs a transaction on the
    // shared db connection that this pass already holds open. If it fails,
    // its ROLLBACK discards the labels that this pass just committed. Every
    // early return below is inside the try/finally, so the code always
    // releases the slot, also on the not-ready path.
    claimJob(id, "diarize", { done: 0, total: 0, failed: 0 });
    try {
      // Pre-flight probe (spec §4/§8's existing cheap, local, no-network
      // check): a build with no diarize binary or a missing/corrupt model
      // bundle must not report a false "ok" — that's exactly the gap this
      // action exists to close (investigation finding (a)/(b): silent
      // no-op reads as success).
      const readiness = await probeDiarizationModels(deps);
      if (readiness.status !== "ready") {
        return c.json(
          {
            error:
              readiness.status === "not-ready"
                ? "Speaker models are missing from this build"
                : "Speaker identification isn't available in this build",
          },
          409,
        );
      }

      // specs/meeting-speaker-naming.md §6.3: whether label "3" means the
      // same real person before and after a second diarizer run depends on
      // clustering stability nothing in this codebase guarantees — treat
      // this the same as re-transcribe for the naming layer. Checked
      // *before* the pass runs (not just deleted unconditionally after) so
      // the response can report whether there was actually something to
      // lose.
      const hadMapping =
        (
          db
            .prepare(
              "SELECT COUNT(*) AS c FROM meeting_speakers WHERE meeting_id = ?",
            )
            .get(id) as { c: number }
        ).c > 0;

      // Ignores getMeetingDiarizationEnabledSetting() by design: an
      // explicit "Identify speakers" click wins over the global toggle.
      // The pass only ever UPDATEs speaker_label on already-persisted
      // rows (never DELETEs/INSERTs), so a failure mid-pass can't corrupt
      // existing labels — same graceful-degrade contract as the automatic
      // pass in runTranscribeJob.
      await runDiarizationPass(id, audioDir, deps);
      db.prepare("DELETE FROM meeting_speakers WHERE meeting_id = ?").run(id);
      const counts = db
        .prepare(
          `SELECT speaker_label FROM meeting_segments
           WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL`,
        )
        .all(id) as unknown as { speaker_label: string }[];
      const labeledCount = counts.length;
      const speakerCount = new Set(counts.map((r) => r.speaker_label)).size;
      // The new speaker_label values just committed above must reach the
      // on-disk transcript.md (and transcript-enhanced.md if an Enhance
      // pass already ran) — same refresh /enhance does below. Without this
      // the standalone "Identify speakers" action leaves the DB and the
      // exported markdown disagreeing indefinitely, since nothing else
      // rewrites these files after this route returns.
      writeTranscriptMarkdown(id, audioDir);
      return c.json({
        ok: true,
        labeledCount,
        speakerCount,
        mappingReset: hadMapping,
      });
    } catch (err) {
      // Defense-in-depth, matching runTranscribeJob's call site: in normal
      // operation runDiarizationPass degrades in-function and never
      // throws.
      const message = errorMessage(err);
      log.error(`meeting ${id}: identify speakers failed: ${message}`);
      return c.json({ error: message }, 500);
    } finally {
      releaseJob(id);
    }
  })
  // Meeting speaker naming (specs/meeting-speaker-naming.md §6.1): one call
  // powers the whole naming/merge dialog — no per-row round-trip.
  .get("/:id/speakers", (c) => {
    const id = c.req.param("id");
    const db = getDb();
    const meeting = db.prepare("SELECT id FROM meetings WHERE id = ?").get(id);
    if (!meeting) return c.json({ error: "Not found" }, 404);

    const labelRows = db
      .prepare(
        `SELECT speaker_label AS label, COUNT(*) AS segmentCount,
                (SELECT COALESCE(enhanced_text, text) FROM meeting_segments s2
                 WHERE s2.meeting_id = meeting_segments.meeting_id
                   AND s2.source = 'system' AND s2.speaker_label = meeting_segments.speaker_label
                 ORDER BY LENGTH(COALESCE(enhanced_text, text)) DESC LIMIT 1) AS quote
         FROM meeting_segments
         WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL
         GROUP BY speaker_label`,
      )
      .all(id) as unknown as {
      label: string;
      segmentCount: number;
      quote: string | null;
    }[];
    const unlabeledCount = (
      db
        .prepare(
          `SELECT COUNT(*) AS c FROM meeting_segments
           WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NULL`,
        )
        .get(id) as { c: number }
    ).c;
    const speakerRows = db
      .prepare(
        `SELECT speaker_label, display_name, suggested_name, suggested_evidence, suggested_kind, merged_into, confirmed_at, auto_assigned, auto_source, auto_confidence
         FROM meeting_speakers WHERE meeting_id = ?`,
      )
      .all(id) as unknown as {
      speaker_label: string;
      display_name: string | null;
      suggested_name: string | null;
      suggested_evidence: string | null;
      suggested_kind: string | null;
      merged_into: string | null;
      confirmed_at: number | null;
      auto_assigned: number | null;
      auto_source: string | null;
      auto_confidence: number | null;
    }[];
    const byLabel = new Map(speakerRows.map((r) => [r.speaker_label, r]));

    const speakers = labelRows.map((r) => {
      const row = byLabel.get(r.label);
      return {
        label: r.label,
        segmentCount: r.segmentCount,
        quote: r.quote ? r.quote.slice(0, 140) : null,
        displayName: row?.display_name ?? null,
        suggestedName: row?.suggested_name ?? null,
        suggestedEvidence: row?.suggested_evidence ?? null,
        // NULL (pre-hardening row, or the LLM omitted the field) reads as
        // "name" — the pre-hardening contract's only kind
        // (specs/meeting-speaker-naming.md §5.2/§5.3). `as const` keeps the
        // literal union in the client's inferred response type.
        suggestedKind:
          row?.suggested_kind === "role"
            ? ("role" as const)
            : ("name" as const),
        mergedInto: row?.merged_into ?? null,
        autoAssigned: row?.auto_assigned === 1,
        autoSource:
          row?.auto_source === "voiceprint" ||
          row?.auto_source === "calendar_1on1"
            ? (row.auto_source as "voiceprint" | "calendar_1on1")
            : null,
        autoConfidence:
          typeof row?.auto_confidence === "number" ? row.auto_confidence : null,
      };
    });
    // Powers the Summary tab's staleness hint (specs/meeting-speaker-
    // naming.md §9.2) without a second endpoint: the client compares this
    // against meeting_summaries.created_at, already available on GET /:id.
    // Real-E2E fix: reads MAX(confirmed_at), NOT MAX(updated_at) — the
    // latter is bumped by Enhance's own suggestion upserts, which are
    // evidence, never a user-confirmed change, and must never mark an
    // already-generated summary stale on their own.
    const confirmedUpdates = speakerRows
      .map((r) => r.confirmed_at)
      .filter((v): v is number => v != null);
    const latestSpeakerUpdate =
      confirmedUpdates.length > 0 ? Math.max(...confirmedUpdates) : null;
    return c.json({ speakers, unlabeledCount, latestSpeakerUpdate });
  })
  // specs/meeting-speaker-naming.md §6.2: partial update of one speaker's
  // confirmed name and/or merge target. Same partial-update idiom as
  // PATCH /:id — only the fields present in the body change.
  .patch(
    "/:id/speakers/:label",
    zValidator("json", speakerPatchSchema),
    (c) => {
      const id = c.req.param("id");
      const label = c.req.param("label");
      const { displayName, mergedInto } = c.req.valid("json");
      const db = getDb();
      const result = patchMeetingSpeaker(db, id, label, {
        ...(displayName !== undefined ? { displayName } : {}),
        ...(mergedInto !== undefined ? { mergedInto } : {}),
      });
      if (!result.ok) {
        return c.json({ error: result.error }, result.status);
      }

      const row = db
        .prepare("SELECT audio_dir FROM meetings WHERE id = ?")
        .get(id) as { audio_dir: string | null } | undefined;
      // Every route that changes what renders must refresh transcript.md /
      // transcript-enhanced.md so they never drift from the DB — best-effort,
      // never fails the PATCH itself (writeTranscriptMarkdown's own contract).
      if (row?.audio_dir) writeTranscriptMarkdown(id, row.audio_dir);

      return c.json({ ok: true });
    },
  )
  // Summarize the merged transcript. 202 + background run + poll: the run
  // takes the meeting's job slot before the first await, the renderer polls
  // GET /:id for `job` (progress, queued) and for the persisted `summary`, and
  // reads the run record for a failure (specs/meeting-enhance-agentic.md 3.4.2).
  .post("/:id/summarize", (c) =>
    startRunResponse(c, c.req.param("id"), "summarize"),
  )
  // Generate title (auto title, owner decision 8): one AI call now, from the
  // stored summary. It writes over any title, also one the user typed; the
  // title is then the AI's again. It answers when the title is written.
  .post("/:id/title/generate", async (c) => {
    const id = c.req.param("id");
    try {
      const result = await generateMeetingTitle(id, titleDeps(), {
        force: true,
        startedBy: "button",
        signal: c.req.raw.signal,
      });
      if (result.status === "gone") {
        return c.json(
          meetingTitleGenerateErrorSchema.parse({
            error: "Not found",
            code: "not_found",
          }),
          404,
        );
      }
      if (result.status !== "ok") {
        return c.json(
          meetingTitleGenerateErrorSchema.parse({
            error: "The meeting has no summary yet",
            code: "no_summary",
          }),
          409,
        );
      }
      return c.json(
        meetingTitleGenerateResponseSchema.parse({
          ok: true,
          title: result.title,
          title_source: "ai",
        }),
      );
    } catch (err) {
      if (err instanceof ModelUnavailableError) {
        return c.json(
          meetingTitleGenerateErrorSchema.parse({
            error: "No AI model is set up. Add one in Settings > Models.",
            code: "no_llm",
          }),
          409,
        );
      }
      log.warn(`meeting ${id}: generate title failed: ${String(err)}`);
      return c.json(
        meetingTitleGenerateErrorSchema.parse({
          error: "The AI model could not write a title",
          code: "llm_failed",
        }),
        502,
      );
    }
  })
  // LLM cleanup pass (Enhance) over the merged transcript. It starts one
  // run with the stages `enhance` and `summarize` (3.6). 202 + background run
  // + poll, like /summarize. Never destructive: only UPDATEs
  // meeting_segments.enhanced_text on existing rows.
  .post("/:id/enhance", (c) =>
    startRunResponse(c, c.req.param("id"), "enhance"),
  )
  // The previous summaries of a meeting, newest first (specs/meeting-folder-
  // batch.md 5). The save copies a summary here when a new one replaces it.
  .get("/:id/summary-versions", (c) => {
    const id = c.req.param("id");
    if (!getMeetingRow(id)) return c.json({ error: "Not found" }, 404);
    const rows = getDb()
      .prepare(
        `SELECT id, markdown, llm_provider, llm_model, created_at, replaced_at,
                partial
         FROM meeting_summary_versions WHERE meeting_id = ? ORDER BY id DESC`,
      )
      .all(id) as unknown as Array<{
      id: number;
      markdown: string | null;
      llm_provider: string | null;
      llm_model: string | null;
      created_at: number | null;
      replaced_at: number;
      partial: number | null;
    }>;
    return c.json(
      meetingSummaryVersionsResponseSchema.parse({
        items: rows.map((r) => ({ ...r, partial: r.partial === 1 })),
      }),
    );
  })
  // Merged, speaker-labeled ("Me"/"Them") transcript.
  .get("/:id/transcript", (c) => {
    const id = c.req.param("id");
    const row = getMeetingRow(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    return c.json({ segments: loadMergedTranscript(id, row.audio_dir) });
  })
  .get("/:id", (c) => {
    const db = getDb();
    const id = c.req.param("id");
    const row = getMeetingRow(id);
    if (!row) return c.json({ error: "Not found" }, 404);
    const counts = db
      .prepare(
        `SELECT COUNT(*) AS total,
                SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END) AS failed
         FROM meeting_segments WHERE meeting_id = ?`,
      )
      .get(id) as unknown as { total: number; failed: number | null };
    const summary = db
      .prepare("SELECT * FROM meeting_summaries WHERE meeting_id = ?")
      .get(id) as
      | {
          meeting_id: string;
          markdown: string | null;
          llm_provider: string | null;
          llm_model: string | null;
          input_tokens: number | null;
          output_tokens: number | null;
          cost_usd: number | null;
          created_at: number | null;
          partial: number | null;
        }
      | undefined;
    return c.json(
      meetingDetailResponseSchema.parse({
        ...omitCalendarColumns(row),
        retention_exempt: row.retention_exempt === 1,
        speaker_names_lost: parseLostNames(row),
        display_status: meetingDisplayStatus(row),
        tags: getMeetingTags(id),
        calendar: toCalendarEvent(row),
        /** Live job progress, or null when no job is running. `kind` names the
         * holder so the renderer can tell a cancellable summarize job from a
         * non-cancellable diarize/enhance pass without a second round-trip. */
        job: getJob(id),
        segment_counts: { total: counts.total, failed: counts.failed ?? 0 },
        ...loadTrackState(row),
        // `partial`: repaired from a cut answer (PR #258). NULL is complete.
        summary: summary
          ? { ...summary, partial: summary.partial === 1 }
          : null,
      } satisfies MeetingDetail),
    );
  })
  // Slice and return a short WAV clip for a single transcript segment so the
  // renderer can click any phrase to hear that exact moment without loading
  // the full meeting audio into memory.
  .get("/:id/audio-clip", (c) => {
    const id = c.req.param("id");
    const row = getMeetingRow(id);
    if (!row?.audio_dir) {
      return c.json({ error: "Audio unavailable" }, 404);
    }
    const rawStart = Number(c.req.query("startMs"));
    if (!Number.isFinite(rawStart) || rawStart < 0) {
      return c.json({ error: "Invalid startMs" }, 400);
    }
    const rawEndParam = c.req.query("endMs");
    const rawEnd =
      rawEndParam !== undefined ? Number(rawEndParam) : rawStart + 8_000;
    if (!Number.isFinite(rawEnd) || rawEnd < rawStart) {
      return c.json({ error: "Invalid endMs" }, 400);
    }
    const source = c.req.query("source") === "mic" ? "mic" : "system";
    const primary = join(
      row.audio_dir,
      source === "mic" ? MIC_WAV : SYSTEM_WAV,
    );
    const fallback = join(
      row.audio_dir,
      source === "mic" ? SYSTEM_WAV : MIC_WAV,
    );
    const wavPath = existsSync(primary)
      ? primary
      : existsSync(fallback)
        ? fallback
        : null;
    if (!wavPath) {
      return c.json({ error: "Audio file unavailable" }, 404);
    }
    const fd = openSync(wavPath, "r");
    try {
      const info = readWavInfo(wavPath);
      const totalMs = wavDurationMs(info);
      if (totalMs <= 0) {
        return c.json({ error: "Audio clip empty" }, 404);
      }
      const padStart = Math.max(0, Math.floor(rawStart) - 150);
      const maxEnd = Math.min(totalMs, padStart + 60_000);
      const padEnd = Math.min(
        maxEnd,
        Math.max(padStart + 500, Math.ceil(rawEnd) + 250),
      );
      if (padEnd <= padStart) {
        return c.json({ error: "Audio clip out of range" }, 404);
      }
      const clip = sliceWav(fd, info, padStart, padEnd);
      return new Response(new Uint8Array(clip), {
        status: 200,
        headers: {
          "Content-Type": "audio/wav",
          "Content-Length": String(clip.byteLength),
          "Cache-Control": "no-store",
        },
      });
    } catch {
      return c.json({ error: "Failed to read audio clip" }, 500);
    } finally {
      closeSync(fd);
    }
  })
  .delete("/:id", (c) => {
    const db = getDb();
    const id = c.req.param("id");
    // Ask any running job to stop BEFORE the row goes away
    // (specs/meeting-transcription-v2.md §3.2): the cancellable kinds
    // (transcribe, retry-failed, summarize, enhance) poll this flag and
    // wind down between steps. Without it, an auto-run Enhance would keep
    // calling the LLM for a deleted meeting and then trip the
    // meeting_speakers foreign key on its end write. DELETE never 409s on
    // a running job — the row is deleted either way; the job just stops.
    if (hasJob(id)) requestCancel(id);
    const row = db
      .prepare("SELECT audio_dir FROM meetings WHERE id = ?")
      .get(id) as { audio_dir: string | null } | undefined;
    // Remove the audio directory alongside the row, but only when it lives
    // inside the meetings root under the app data dir (the recorder always
    // writes to <userData>/meetings/<id>/) — never follow an arbitrary path.
    if (row?.audio_dir) {
      const dir = resolve(row.audio_dir);
      const root = meetingsRootDir();
      if (root && dir.startsWith(root + sep)) {
        try {
          rmSync(dir, { recursive: true, force: true });
        } catch (err) {
          log.warn(`Failed to remove audio dir for ${id}: ${String(err)}`);
        }
      }
    }
    db.prepare("DELETE FROM meetings WHERE id = ?").run(id);
    // The cascade filled meeting_chunk_gc. Wake the search indexer so it
    // deletes the vectors soon (specs/local-semantic-search.md 6.6).
    notifyMeetingChanged(id);
    return c.json({ ok: true });
  });

export default meetings;
