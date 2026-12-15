import type { AsrTranscriptMode } from "@openstyle/validations";
import type { AsrVocabularyBias } from "../vocabulary-bias.js";

export interface StreamCallbacks {
  onReady: (model: string) => void;
  onPartial: (text: string) => void;
  /** `language`: the ISO-639-1 code that the ASR detected, when it gave one. */
  onFinal: (text: string, language?: string) => void;
  onError: (message: string, code?: string) => void;
  onClose: () => void;
}

export interface StreamSession {
  sendAudio(chunk: ArrayBuffer): void;
  /** Clear per-recording transcript state without tearing down the socket. */
  reset?(): void;
  /**
   * Resolves when the session can run inference (e.g. MLX worker loaded).
   * Audio may be sent before this completes; providers should buffer it.
   */
  waitUntilReady?(): Promise<void>;
  /** Update the app context forwarded to the upstream provider (if supported). */
  setContext?(context: string | null): void;
  /** Set the audio duration (ms) to include with the next commit (if supported). */
  setAudioDurationMs?(ms: number): void;
  commit(): void;
  cancel(): void;
  close(): void;
}

export interface TranscribeOptions {
  audio: Uint8Array;
  model: string;
  apiKey: string;
  /** ISO-639-1 language hint; omitted lets the model auto-detect. */
  language?: string;
  /** ASR-only vocabulary bias for the first recognition pass. */
  bias?: AsrVocabularyBias | null;
  appContext?: string | null;
  /** Request native word-level timestamps when the provider/model supports them. */
  wordTimestamps?: boolean;
  /** Native ASR transcript mode for models that support built-in cleanup (`clean` vs `verbatim`). */
  transcriptMode?: AsrTranscriptMode;
}

export interface TranscribeResult {
  text: string;
  /** The ISO-639-1 code that the ASR detected. Only a real detection: a
   * provider with a fixed language leaves it out. */
  language?: string;
  segments?: Array<{
    text: string;
    startSecond: number;
    endSecond: number;
  }>;
  words?: Array<{
    text: string;
    start: number;
    end: number;
  }>;
  durationInSeconds?: number;
}

export interface StreamingSessionOptions {
  apiKey: string;
  model: string;
  /**
   * Normalized ISO-639-1 language hints (never "auto"); empty/undefined means
   * auto-detect, which each provider must translate to its own wire value.
   * Providers that accept multiple hints (e.g. Soniox `language_hints`) use the
   * whole list; single-language providers use the first (primary) code.
   */
  languages?: string[];
  translate?: boolean;
  /** ASR-only vocabulary bias for the first recognition pass. */
  bias?: AsrVocabularyBias | null;
  appContext?: string | null;
  /** Native ASR transcript mode for models that support built-in cleanup (`clean` vs `verbatim`). */
  transcriptMode?: AsrTranscriptMode;
  /**
   * Cleanup preferences for server-side post-processing providers. Mirrors the
   * batch `/v2/transcribe` payload so streaming and batch behave identically.
   */
  callbacks: StreamCallbacks;
}

export interface TranscriptionProvider {
  readonly providerId: string;
  transcribe(opts: TranscribeOptions): Promise<TranscribeResult>;
  /** Live partials/finals over the websocket stream route. */
  supportsStreaming(modelId: string): boolean;
  /**
   * Session transport over the websocket stream route, even when the provider
   * only emits a single final transcript on commit.
   */
  supportsSessionTransport?(modelId: string): boolean;
  openStreamingSession?(opts: StreamingSessionOptions): StreamSession;
}

/** Upper bound for one-shot cloud transcription requests. */
export const CLOUD_TRANSCRIBE_TIMEOUT_MS = 120_000;

export function stripProviderPrefix(modelId: string): string {
  const idx = modelId.indexOf("/");
  return idx >= 0 ? modelId.slice(idx + 1) : modelId;
}
