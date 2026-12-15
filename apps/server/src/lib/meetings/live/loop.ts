/**
 * The live loop (issue #375, specs/live-chat.md section 1).
 *
 * One loop runs for each recording while the setting `live_chat_enabled` is
 * "true". Every 2 s it reads the new PCM of each channel from the growing
 * WAV. A segment that ended at least 800 ms ago is final. The ASR model reads
 * it once, and the loop moves the cursor. The open tail is read again at each
 * tick as partial text. The cursor does not move for it.
 *
 * Two rules keep the text steady:
 * - The language is locked. The loop uses the language of the meeting when it
 *   is set. Else it detects the language once, on the first 10 s of speech,
 *   and passes it to every later read (`lockLanguage`).
 * - A segment with no speech is not read. The loop applies the same two gates
 *   as the full pass (`transcriber.ts`, `transcribeChunk`): the Silero speech
 *   spans, and the voiced time of the mic.
 *
 * There is one ASR worker. The loop never runs while a dictation runs, and the
 * stop of the recording waits for the loop before the final pass starts.
 */
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { collapseAsrLineBreaks } from "@openstyle/stt";
import { createAppLogger, errorMessage } from "@openstyle/utils";
import {
  MIC_WAV,
  parseAsrTranscriptMode,
  SETTINGS_KEYS,
  SYSTEM_WAV,
} from "@openstyle/validations";
import { wavHeader } from "../../audio/wav.js";
import { COREML_ASR_PROVIDER_ID } from "../../coreml-asr/constants.js";
import { getCoreMlModelStatus } from "../../coreml-asr/models.js";
import {
  canRunCoreMlAsr,
  transcribeWithCoreMlAsr,
} from "../../coreml-asr/server.js";
import { getDb, readSetting } from "../../db.js";
import { isDictationActive } from "../../dictation-activity.js";
import { getLanguagesSetting } from "../../language.js";
import { MLX_ASR_PROVIDER_ID } from "../../mlx-asr/constants.js";
import { resolveMlxLanguage } from "../../mlx-asr/language.js";
import { getMlxModelStatus } from "../../mlx-asr/models.js";
import { canRunMlxAsr, transcribeWithMlxAsr } from "../../mlx-asr/server.js";
import { getProvider } from "../../streaming/registry.js";
import { stripProviderPrefix } from "../../streaming/types.js";
import { pickDeclaredLanguage, readMeetingLanguage } from "../language.js";
import { isHallucination } from "../merge.js";
import {
  MIN_MIC_VOICED_MS,
  type Segment,
  type SpeechSpan,
  totalSpeechMs,
} from "../segmenter.js";
import { createDefaultTranscriberDeps } from "../transcriber.js";
import { attachSpeechSpans, detectSpeechSpans } from "../vad.js";
import { isRecordingPaused, setRecordingPaused } from "./pause.js";
import {
  addFinalLine,
  countSkippedTick,
  dropLive,
  getFinalLines,
  type LiveLine,
  type LiveSource,
  openLive,
  setFinalText,
  setLiveStatus,
  setPartialLine,
} from "./store.js";
import { LIVE_SAMPLE_RATE, planTail, readPcmFrom, slicePcm } from "./tail.js";

const log = createAppLogger("meeting-live");

const TICK_MS = 2000;
/** Stop never waits longer than this for a running tick. */
const STOP_WAIT_MS = 20_000;
/** At Stop the loop reads the rest of the audio. It stops after this time. */
const STOP_FLUSH_MS = 15_000;
/** The language lock waits for this much speech (final lines and the open
 * tail). About 30 words are enough for a text detector. A shorter wait leaves
 * fewer lines with auto language. */
export const LOCK_AFTER_SPEECH_MS = 10_000;
/**
 * A window with no segment is skipped when it is longer than IDLE_SKIP_MS. The
 * loop keeps the last KEEP_IDLE_MS, so a word that starts at the end of the
 * window is not cut, and the noise floor of the next window comes from enough
 * quiet audio. The skip keeps a long silence from growing the window.
 */
const IDLE_SKIP_MS = 30_000;
/** A segment longer than this must hold at least MIN_SPEECH_SHARE of speech. */
const MIN_SHARE_CHECK_MS = 3000;
const MIN_SPEECH_SHARE = 0.1;
const KEEP_IDLE_MS = 10_000;
const SOURCES: readonly LiveSource[] = ["mic", "system"];

/** What the live loop knows about the model and the language. */
export interface LiveModel {
  providerId: string;
  modelId: string;
  /** The API key of the provider ("local" for on-device engines). */
  apiKey: string;
  /** ISO code of the locked language. Undefined: not locked yet. */
  language?: string;
  /** The languages of the setting. Empty means auto. */
  declared: string[];
}

/** What the loop needs from the outside. Tests replace it. */
export interface LiveDeps {
  isEnabled: () => boolean;
  /** The ASR model of the meeting setting, or the reason it cannot be used. */
  resolveModel: (
    meetingId: string,
  ) => Promise<LiveModel | { unavailable: string }>;
  transcribe: (opts: {
    providerId: string;
    modelId: string;
    apiKey: string;
    /** ISO code, or undefined for auto. */
    language?: string;
    pcm: Uint8Array;
  }) => Promise<string>;
  /**
   * Silero speech spans of one window of PCM, in ms from the start of the
   * window. Null means "no VAD data": the loop then uses the voiced gate only,
   * as the full pass does.
   */
  detectSpeech: (
    pcm: Int16Array,
    source: LiveSource,
  ) => Promise<SpeechSpan[] | null>;
  /**
   * The language of the early text: one of `declared`, or (declared is empty)
   * any language that the model supports. Null when the text does not decide.
   */
  detectLanguage: (opts: {
    text: string;
    declared: string[];
    providerId: string;
    modelId: string;
  }) => Promise<string | null>;
  /** Save the locked language of a meeting (like the full pass does). */
  persistLanguage: (meetingId: string, language: string) => void;
  isDictationActive: () => boolean;
  tickMs: number;
  /** Max ms a single read may take. Defaults to TRANSCRIBE_TIMEOUT_MS. */
  readTimeoutMs?: number;
}

/**
 * The language that is known at the start: the language of the meeting
 * (`meetings.language`, set by the user or by an earlier run), else the only
 * language of the setting. With more than one language, or with auto, nothing
 * is known: the loop locks the language after the first speech.
 */
export function knownLanguage(
  meetingLanguage: string | undefined,
  declared: readonly string[],
): string | undefined {
  if (meetingLanguage) return meetingLanguage;
  return declared.length === 1 ? declared[0] : undefined;
}

/** A VAD helper that works on a file. The window goes to a temp WAV. */
async function speechSpansOfWindow(
  pcm: Int16Array,
  source: LiveSource,
): Promise<SpeechSpan[] | null> {
  const dir = mkdtempSync(join(tmpdir(), "openstyle-live-vad-"));
  try {
    const path = join(dir, `${source}.wav`);
    const data = Buffer.from(pcm.buffer, pcm.byteOffset, pcm.byteLength);
    writeFileSync(
      path,
      Buffer.concat([
        wavHeader(
          { sampleRate: LIVE_SAMPLE_RATE, channels: 1, bitsPerSample: 16 },
          data.length,
        ),
        data,
      ]),
    );
    return await detectSpeechSpans(
      path,
      (pcm.length / LIVE_SAMPLE_RATE) * 1000,
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

export const defaultLiveDeps: LiveDeps = {
  isEnabled: () => readSetting(SETTINGS_KEYS.liveChatEnabled) === "true",
  resolveModel: async (meetingId) => {
    // The live loop uses the same model as the final pass: the meeting
    // setting when it is set, else the dictation voice model (see
    // `createDefaultTranscriberDeps`). Any provider works.
    const deps = await createDefaultTranscriberDeps();
    let config;
    try {
      config = deps.resolveConfig();
    } catch (err) {
      const message = errorMessage(err);
      log.info(`Live model: ${message}`);
      if (/No API key/i.test(message)) return { unavailable: "no_api_key" };
      return { unavailable: "no_model" };
    }
    const provider = getProvider(config.providerId);
    if (!provider) return { unavailable: "no_provider" };
    const modelId = stripProviderPrefix(config.modelId);
    if (config.providerId === MLX_ASR_PROVIDER_ID) {
      // The single MLX worker: keep the dictation model or a second model
      // out of the way, as the final pass does.
      if (!canRunMlxAsr()) return { unavailable: "worker_missing" };
      if (getMlxModelStatus(modelId)?.status !== "ready") {
        return { unavailable: "model_missing" };
      }
    }
    if (config.providerId === COREML_ASR_PROVIDER_ID) {
      if (!canRunCoreMlAsr()) return { unavailable: "worker_missing" };
      if (getCoreMlModelStatus(modelId)?.status !== "ready") {
        return { unavailable: "model_missing" };
      }
    }
    const declared = getLanguagesSetting();
    const language = knownLanguage(readMeetingLanguage(meetingId), declared);
    return {
      providerId: config.providerId,
      modelId,
      apiKey: config.apiKey,
      declared,
      ...(language ? { language } : {}),
    };
  },
  transcribe: async ({ providerId, modelId, apiKey, language, pcm }) => {
    const transcriptMode = parseAsrTranscriptMode(
      readSetting(SETTINGS_KEYS.asrTranscriptMode),
    );
    // local MLX: the direct worker call keeps the worker loaded across ticks.
    if (providerId === MLX_ASR_PROVIDER_ID) {
      const { text } = await transcribeWithMlxAsr({
        modelId,
        audio: pcm,
        pcmSampleRate: LIVE_SAMPLE_RATE,
        language: resolveMlxLanguage(modelId, language),
        transcriptMode,
        deferUnload: true,
      });
      return collapseAsrLineBreaks(text).trim();
    }
    if (providerId === COREML_ASR_PROVIDER_ID) {
      const { text } = await transcribeWithCoreMlAsr({
        modelId,
        audio: pcm,
        pcmSampleRate: LIVE_SAMPLE_RATE,
        language,
        transcriptMode,
        deferUnload: true,
      });
      return collapseAsrLineBreaks(text).trim();
    }
    const provider = getProvider(providerId);
    if (!provider) return "";
    const data = Buffer.from(pcm.buffer, pcm.byteOffset, pcm.byteLength);
    const audio = Buffer.concat([
      wavHeader(
        { sampleRate: LIVE_SAMPLE_RATE, channels: 1, bitsPerSample: 16 },
        data.length,
      ),
      data,
    ]);
    const result = await provider.transcribe({
      audio,
      model: modelId,
      apiKey,
      ...(language ? { language } : {}),
      transcriptMode,
    });
    return collapseAsrLineBreaks(result.text).trim();
  },
  detectSpeech: speechSpansOfWindow,
  detectLanguage: async ({ text, declared, providerId, modelId }) => {
    const { detectAll } = await import("tinyld");
    // Declared languages: the same choice as the full pass
    // (`pickDeclaredLanguage`, meetings/language.ts).
    if (declared.length > 0)
      return pickDeclaredLanguage(text, declared, detectAll);
    // Auto: the best candidate that the model can be told about. A local MLX
    // model gets the same filter as the final pass; other providers take any
    // ISO code.
    const hit = detectAll(text).find(
      (c) =>
        providerId !== MLX_ASR_PROVIDER_ID ||
        resolveMlxLanguage(modelId, c.lang) !== undefined,
    );
    return hit?.lang ?? null;
  },
  persistLanguage: (meetingId, language) => {
    getDb()
      .prepare("UPDATE meetings SET language = ? WHERE id = ?")
      .run(language, meetingId);
  },
  isDictationActive,
  tickMs: TICK_MS,
};

/** A final line that the loop read before the language was locked. */
interface EarlyLine {
  source: LiveSource;
  startMs: number;
  endMs: number;
}

interface LoopState {
  meetingId: string;
  audioDir: string;
  deps: LiveDeps;
  model: LiveModel;
  /** The locked language (ISO). Undefined until it is known. */
  language: string | undefined;
  /** True when the loop must still decide the language after the first speech. */
  lockPending: boolean;
  /** Speech ms and lines that were read before the lock. */
  early: EarlyLine[];
  earlySpeechMs: number;
  /** The text and speech time of the open tail of each channel, read before
   * the lock. The lock uses it, so it does not wait for the tail to close. */
  openProbe: Partial<Record<LiveSource, { text: string; speechMs: number }>>;
  committedMs: Record<LiveSource, number>;
  stopped: boolean;
  /** The loop must stop reading new segments after this time (ms epoch). */
  deadline: number | null;
  warm: boolean;
  timer: ReturnType<typeof setTimeout> | null;
  running: Promise<void> | null;
}

const loops = new Map<string, LoopState>();

/** True while a loop runs for this meeting. */
export function isLiveRunning(meetingId: string): boolean {
  return loops.has(meetingId);
}

function wavPath(state: LoopState, source: LiveSource): string {
  return join(state.audioDir, source === "mic" ? MIC_WAV : SYSTEM_WAV);
}

/**
 * Skip a segment with no speech. The same two gates as the full pass
 * (`transcriber.ts`, `transcribeChunk`): a segment with VAD data and no speech
 * span is silence or noise, on both channels. A mic segment with too little
 * voiced time is the noise floor and clicks.
 */
function isSilent(source: LiveSource, seg: Segment): boolean {
  if (seg.speechSpans !== undefined) {
    if (seg.speechSpans.length === 0) return true;
    // A long segment with only a blip of speech is noise (typing, a chair,
    // a breath) that the energy gate joined into one segment. The full pass
    // reads it too, but there the text is not shown while it grows.
    const length = seg.endMs - seg.startMs;
    if (
      length > MIN_SHARE_CHECK_MS &&
      totalSpeechMs(seg.speechSpans) < length * MIN_SPEECH_SHARE
    ) {
      return true;
    }
  }
  return (
    source === "mic" &&
    seg.voicedMs !== undefined &&
    seg.voicedMs < MIN_MIC_VOICED_MS
  );
}

function speechMsOf(seg: Segment): number {
  return seg.speechSpans !== undefined
    ? totalSpeechMs(seg.speechSpans)
    : seg.endMs - seg.startMs;
}

/** A read never waits longer than this: a slow or down provider must not
 * freeze the live view. A read that times out returns "". */
const TRANSCRIBE_TIMEOUT_MS = 10_000;

/** Race a promise against a timeout. Rejects with what the timeout says. */
function withTimeout<T>(promise: Promise<T>, ms: number): Promise<T> {
  return Promise.race([
    promise,
    new Promise<never>((_, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`Live read timed out after ${ms}ms`)),
        ms,
      );
      timer.unref?.();
    }),
  ]);
}

/** Read one segment. Returns "" for silence phrases and failed reads. */
async function readText(
  state: LoopState,
  pcm: Int16Array,
  fromMs: number,
  seg: Pick<Segment, "startMs" | "endMs">,
): Promise<string> {
  let text = "";
  try {
    text = await withTimeout(
      state.deps.transcribe({
        providerId: state.model.providerId,
        modelId: state.model.modelId,
        apiKey: state.model.apiKey,
        language: state.language,
        pcm: slicePcm(pcm, fromMs, seg),
      }),
      state.deps.readTimeoutMs ?? TRANSCRIBE_TIMEOUT_MS,
    );
  } catch (err) {
    log.warn(`Live read failed: ${errorMessage(err)}`);
    return "";
  }
  state.warm = true;
  if (isHallucination({ startMs: seg.startMs, endMs: seg.endMs, text })) {
    return "";
  }
  return text;
}

function pastDeadline(state: LoopState): boolean {
  return state.deadline !== null && Date.now() > state.deadline;
}

async function tickChannel(
  state: LoopState,
  source: LiveSource,
  closeAfterMs?: number,
): Promise<void> {
  const fromMs = state.committedMs[source];
  const pcm = readPcmFrom(wavPath(state, source), fromMs);
  if (!pcm || pcm.length === 0) return;
  const plan = planTail(pcm, fromMs, closeAfterMs);
  const candidates = [...plan.closed, ...(plan.open ? [plan.open] : [])];
  if (candidates.length === 0) {
    // Nothing to read. Skip the idle audio, so the next window stays short.
    if (plan.totalMs > IDLE_SKIP_MS) {
      state.committedMs[source] = Math.floor(
        fromMs + plan.totalMs - KEEP_IDLE_MS,
      );
    }
    setPartialLine(state.meetingId, source, null);
    return;
  }
  // Speech spans of the window (Silero). Null keeps the voiced gate only.
  const spans = await state.deps.detectSpeech(pcm, source).catch(() => null);
  const shifted =
    spans === null
      ? null
      : spans.map((s) => ({
          startMs: s.startMs + fromMs,
          endMs: s.endMs + fromMs,
        }));
  const withSpans = (segs: Segment[]): Segment[] =>
    attachSpeechSpans(segs, shifted);
  for (const seg of withSpans(plan.closed)) {
    if (state.stopped || pastDeadline(state)) return;
    if (!isSilent(source, seg)) {
      const text = await readText(state, pcm, fromMs, seg);
      if (text) {
        addFinalLine(state.meetingId, {
          source,
          startMs: seg.startMs,
          endMs: seg.endMs,
          text,
          final: true,
        });
        if (state.lockPending) {
          state.early.push({
            source,
            startMs: seg.startMs,
            endMs: seg.endMs,
          });
          state.earlySpeechMs += speechMsOf(seg);
        }
      }
    }
    state.committedMs[source] = seg.endMs;
  }
  if (state.stopped || pastDeadline(state)) return;
  const open = plan.open ? withSpans([plan.open])[0] : null;
  if (!open || isSilent(source, open)) {
    setPartialLine(state.meetingId, source, null);
    delete state.openProbe[source];
    return;
  }
  const text = await readText(state, pcm, fromMs, open);
  if (state.stopped) return;
  if (state.lockPending && text) {
    state.openProbe[source] = { text, speechMs: speechMsOf(open) };
  } else {
    delete state.openProbe[source];
  }
  setPartialLine(
    state.meetingId,
    source,
    text ? { source, startMs: open.startMs, endMs: open.endMs, text } : null,
  );
}

/**
 * Lock the language once the loop has read enough speech. The lines read
 * before the lock came from a model that ran with auto language. Read them
 * again with the locked language, so the first lines match the rest.
 * Returns when the language is locked or the loop must wait for more speech.
 */
async function lockLanguage(state: LoopState): Promise<void> {
  if (!state.lockPending) return;
  const probes = Object.values(state.openProbe);
  const speechMs =
    state.earlySpeechMs + probes.reduce((n, p) => n + p.speechMs, 0);
  if (speechMs < LOCK_AFTER_SPEECH_MS) return;
  const text = [
    ...getFinalLines(state.meetingId).map((l) => l.text),
    ...probes.map((p) => p.text),
  ].join(" ");
  const picked = await state.deps
    .detectLanguage({
      text,
      declared: state.model.declared,
      providerId: state.model.providerId,
      modelId: state.model.modelId,
    })
    .catch(() => null);
  // With a declared list, the first language wins when the text does not
  // decide, like the full pass (`resolveMeetingLanguage`).
  const language = picked ?? state.model.declared[0];
  if (!language) return; // Auto, and no language yet: wait for more speech.
  state.language = language;
  state.lockPending = false;
  state.openProbe = {};
  if (state.model.declared.length > 0) {
    // The full pass reuses it (meetings.language, sticky until the user edits).
    try {
      state.deps.persistLanguage(state.meetingId, language);
    } catch (err) {
      log.warn(`Live language not saved: ${errorMessage(err)}`);
    }
  }
  log.info(`Live language locked for ${state.meetingId}: ${language}`);
  const early = state.early;
  state.early = [];
  for (const line of early) {
    if (state.stopped || pastDeadline(state)) return;
    const pcm = readPcmFrom(
      wavPath(state, line.source),
      line.startMs,
      line.endMs,
    );
    if (!pcm || pcm.length === 0) continue;
    const again = await readText(state, pcm, line.startMs, line);
    setFinalText(state.meetingId, line.source, line.startMs, again);
  }
}

async function tick(state: LoopState, closeAfterMs?: number): Promise<void> {
  // A paused recording writes no audio. The final tick at stop still runs.
  if (closeAfterMs === undefined && isRecordingPaused(state.meetingId)) return;
  // The single ASR worker serves dictation first.
  if (state.deps.isDictationActive()) {
    countSkippedTick(state.meetingId);
    return;
  }
  setLiveStatus(state.meetingId, state.warm ? "ready" : "warming");
  for (const source of SOURCES) {
    if (state.stopped || pastDeadline(state)) return;
    try {
      await tickChannel(state, source, closeAfterMs);
    } catch (err) {
      log.warn(`Live tick failed (${source}): ${errorMessage(err)}`);
    }
  }
  try {
    await lockLanguage(state);
  } catch (err) {
    log.warn(`Live language lock failed: ${errorMessage(err)}`);
  }
  if (!state.stopped) setLiveStatus(state.meetingId, "ready");
}

function schedule(state: LoopState): void {
  if (state.stopped) return;
  state.timer = setTimeout(() => {
    state.timer = null;
    state.running = tick(state).finally(() => {
      state.running = null;
      schedule(state);
    });
  }, state.deps.tickMs);
  state.timer.unref?.();
}

/**
 * Start the loop for a recording. It does nothing when the setting is off.
 * It never throws: a problem makes the live state "unavailable".
 */
export async function startLive(
  meetingId: string,
  audioDir: string,
  deps: LiveDeps = defaultLiveDeps,
): Promise<void> {
  if (loops.has(meetingId) || !deps.isEnabled()) return;
  openLive(meetingId);
  const model = await deps.resolveModel(meetingId).catch((err) => ({
    unavailable: errorMessage(err),
  }));
  if ("unavailable" in model) {
    setLiveStatus(meetingId, "unavailable", model.unavailable);
    log.info(`Live chat unavailable for ${meetingId}: ${model.unavailable}`);
    return;
  }
  const state: LoopState = {
    meetingId,
    audioDir,
    deps,
    model,
    language: model.language,
    lockPending: model.language === undefined,
    early: [],
    earlySpeechMs: 0,
    openProbe: {},
    committedMs: { mic: 0, system: 0 },
    stopped: false,
    deadline: null,
    warm: false,
    timer: null,
    running: null,
  };
  loops.set(meetingId, state);
  log.info(
    `Live loop started for ${meetingId} (model ${model.modelId}, language ${model.language ?? "auto, locks after the first speech"})`,
  );
  schedule(state);
}

/** What `stopLive` gives back to the route. */
export interface StoppedLive {
  /** The final lines in time order. Empty when no loop ran. */
  lines: LiveLine[];
  modelId: string | null;
}

/**
 * Stop the loop and drop the live entry. It waits for a running tick, so the
 * single ASR worker is free when the final pass starts. With `flush`, the loop
 * first reads the rest of the audio (the open tail too), for at most
 * STOP_FLUSH_MS, and the route saves the lines as the transcript.
 */
export async function stopLive(
  meetingId: string,
  opts: { flush?: boolean } = {},
): Promise<StoppedLive> {
  const state = loops.get(meetingId);
  let lines: LiveLine[] = [];
  let modelId: string | null = null;
  if (state) {
    state.stopped = true;
    if (state.timer) clearTimeout(state.timer);
    if (state.running) {
      await Promise.race([
        state.running,
        new Promise<void>((resolve) => {
          setTimeout(resolve, STOP_WAIT_MS).unref?.();
        }),
      ]);
    }
    if (opts.flush && !state.running) {
      state.stopped = false;
      state.deadline = Date.now() + STOP_FLUSH_MS;
      try {
        await tick(state, 0);
      } finally {
        state.stopped = true;
      }
    }
    lines = getFinalLines(meetingId);
    modelId = state.model.modelId;
    loops.delete(meetingId);
    log.info(`Live loop stopped for ${meetingId}`);
  }
  dropLive(meetingId);
  setRecordingPaused(meetingId, false);
  return { lines, modelId };
}
