import { collapseAsrLineBreaks } from "@openstyle/stt";
import { createAppLogger } from "@openstyle/utils";
import type { AsrTranscriptMode } from "@openstyle/validations";
import { describeCoreMlSetupBlocker } from "../../coreml-asr/binary.js";
import {
  COREML_ASR_PROVIDER_ID,
  getCoreMlAsrModel,
} from "../../coreml-asr/constants.js";
import {
  getCoreMlModelStatus,
  isCoreMlModelDownloaded,
} from "../../coreml-asr/models.js";
import {
  applyCoreMlAsrRetentionPolicy,
  canRunCoreMlAsr,
  ensureCoreMlServerRunning,
  transcribeWithCoreMlAsr,
} from "../../coreml-asr/server.js";
import { getLanguagesSetting, toIsoLanguage } from "../../language.js";
import { ModelNotDownloadedError } from "../../mlx-asr/model-not-downloaded.js";
import type {
  StreamCallbacks,
  StreamingSessionOptions,
  StreamSession,
  TranscribeOptions,
  TranscribeResult,
  TranscriptionProvider,
} from "../types.js";
import { stripProviderPrefix } from "../types.js";

const log = createAppLogger("coreml-asr");
const STREAM_SAMPLE_RATE = 16_000;

/**
 * Resolves the ISO-639-1 language passed to a Core ML model.
 * Models that do not auto-detect language (WhisperNotes Cohere 2 Nano) fall
 * back to the user's primary configured language (or `"en"`).
 */
function resolveCoreMlLanguage(
  modelId: string,
  requested: string | undefined,
): string | undefined {
  const def = getCoreMlAsrModel(modelId);
  const iso =
    requested && requested !== "auto" ? toIsoLanguage(requested) : undefined;
  if (iso && (!def?.languages || def.languages.includes(iso))) {
    return iso;
  }
  if (def && !def.supportsAutoLanguage) {
    const primary = toIsoLanguage(getLanguagesSetting()[0]);
    if (primary && (!def.languages || def.languages.includes(primary))) {
      return primary;
    }
    return "en";
  }
  return undefined;
}

/** Extract custom vocabulary terms when the Core ML model supports decode-time vocab boosting. */
function extractVocabTerms(
  modelId: string,
  bias: TranscribeOptions["bias"],
): string[] | undefined {
  const def = getCoreMlAsrModel(modelId);
  if (!def?.supportsCustomVocab || !bias) return undefined;
  if ("terms" in bias && Array.isArray(bias.terms) && bias.terms.length > 0) {
    return bias.terms;
  }
  return undefined;
}

export class CoreMlLocalTranscriptionProvider implements TranscriptionProvider {
  readonly providerId = COREML_ASR_PROVIDER_ID;

  async transcribe(opts: TranscribeOptions): Promise<TranscribeResult> {
    const modelId = stripProviderPrefix(opts.model);
    const def = getCoreMlAsrModel(modelId);
    if (def && !isCoreMlModelDownloaded(def)) {
      throw new ModelNotDownloadedError(
        { engine: "coreml", defId: def.id, name: def.displayName },
        "Core ML ASR model is not downloaded yet.",
      );
    }
    if (!canRunCoreMlAsr()) {
      throw new Error(
        describeCoreMlSetupBlocker() ?? "Local Core ML ASR is not available.",
      );
    }
    if (getCoreMlModelStatus(modelId)?.status !== "ready") {
      throw new Error("Core ML ASR model is not downloaded yet.");
    }

    const t0 = Date.now();
    const { text, words } = await transcribeWithCoreMlAsr({
      modelId,
      audio: opts.audio,
      language: resolveCoreMlLanguage(modelId, opts.language),
      wordTimestamps: opts.wordTimestamps,
      transcriptMode: opts.transcriptMode,
      vocab: extractVocabTerms(modelId, opts.bias),
    });

    log.debug(`coreml inference (${modelId}) took ${Date.now() - t0}ms`);

    return {
      text: collapseAsrLineBreaks(text).trim(),
      ...(words?.length ? { words } : {}),
    };
  }

  supportsStreaming(_modelId: string): boolean {
    return false;
  }

  supportsSessionTransport(_modelId: string): boolean {
    return true;
  }

  openStreamingSession(opts: StreamingSessionOptions): StreamSession {
    const modelId = stripProviderPrefix(opts.model);
    return new CoreMlLocalSessionTransport({
      modelId,
      language: resolveCoreMlLanguage(modelId, opts.languages?.[0]),
      transcriptMode: opts.transcriptMode,
      vocab: extractVocabTerms(modelId, opts.bias),
      callbacks: opts.callbacks,
    });
  }
}

class CoreMlLocalSessionTransport implements StreamSession {
  private chunks: Buffer[] = [];
  private sampleCount = 0;
  private closed = false;
  private canceled = false;
  private inFlight = false;
  private committed = false;
  private generation = 0;
  private workerReadyPromise: Promise<void> = Promise.resolve();

  constructor(
    private readonly opts: {
      modelId: string;
      language?: string;
      transcriptMode?: AsrTranscriptMode;
      vocab?: string[];
      callbacks: StreamCallbacks;
    },
  ) {
    this.startWorkerLoad();
  }

  sendAudio(chunk: ArrayBuffer): void {
    if (this.closed || this.canceled) return;
    const buf = Buffer.from(chunk);
    this.chunks.push(buf);
    this.sampleCount += Math.floor(buf.byteLength / 2);
  }

  reset(): void {
    this.chunks = [];
    this.sampleCount = 0;
    this.canceled = false;
    this.inFlight = false;
    this.committed = false;
    this.generation++;
    this.startWorkerLoad();
  }

  waitUntilReady(): Promise<void> {
    return this.workerReadyPromise;
  }

  commit(): void {
    if (this.committed || this.inFlight) return;
    this.committed = true;
    this.runInference();
  }

  cancel(): void {
    this.canceled = true;
    this.chunks = [];
    this.sampleCount = 0;
    this.committed = false;
    this.generation++;
    applyCoreMlAsrRetentionPolicy();
  }

  close(): void {
    this.closed = true;
    this.cancel();
    applyCoreMlAsrRetentionPolicy();
  }

  private startWorkerLoad(): void {
    if (getCoreMlModelStatus(this.opts.modelId)?.status !== "ready") {
      this.workerReadyPromise = Promise.reject(
        new Error("Core ML ASR model is not downloaded yet."),
      );
      this.workerReadyPromise.catch(() => undefined);
      this.opts.callbacks.onError("Core ML ASR model is not downloaded yet.");
      return;
    }

    const generation = this.generation;
    this.workerReadyPromise = ensureCoreMlServerRunning(this.opts.modelId, {
      language: this.opts.language,
    }).then(() => {
      if (this.closed || this.canceled || generation !== this.generation) {
        return;
      }
      this.opts.callbacks.onReady(this.opts.modelId);
    });
    this.workerReadyPromise.catch((err: Error) => {
      if (this.closed || generation !== this.generation) return;
      this.opts.callbacks.onError(err.message);
    });
  }

  private runInference(): void {
    if (this.closed || this.canceled || this.inFlight) return;

    if (this.sampleCount === 0) {
      this.opts.callbacks.onFinal("");
      return;
    }
    if (getCoreMlModelStatus(this.opts.modelId)?.status !== "ready") {
      this.opts.callbacks.onError("Core ML ASR model is not downloaded yet.");
      return;
    }

    const generation = this.generation;
    const audio = Buffer.concat(this.chunks);
    this.inFlight = true;

    void this.workerReadyPromise
      .then(() => {
        if (this.closed || this.canceled || generation !== this.generation) {
          return;
        }
        return transcribeWithCoreMlAsr({
          modelId: this.opts.modelId,
          audio: new Uint8Array(audio),
          pcmSampleRate: STREAM_SAMPLE_RATE,
          language: this.opts.language,
          transcriptMode: this.opts.transcriptMode,
          vocab: this.opts.vocab,
          deferUnload: true,
        });
      })
      .then((result) => {
        if (result === undefined) return;
        if (this.closed || this.canceled || generation !== this.generation) {
          return;
        }
        this.opts.callbacks.onFinal(collapseAsrLineBreaks(result.text).trim());
        applyCoreMlAsrRetentionPolicy();
      })
      .catch((err: Error) => {
        if (this.closed || generation !== this.generation) return;
        this.opts.callbacks.onError(err.message);
      })
      .finally(() => {
        if (this.closed || this.canceled || generation !== this.generation) {
          if (this.closed || this.canceled) {
            applyCoreMlAsrRetentionPolicy();
          }
          return;
        }
        this.inFlight = false;
      });
  }
}
