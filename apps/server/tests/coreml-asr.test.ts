import {
  DEFAULT_ASR_TRANSCRIPT_MODE,
  parseAsrTranscriptMode,
} from "@openstyle/validations";
import { describe, expect, it } from "vitest";
import {
  COREML_ASR_MODELS,
  COREML_ASR_PROVIDER_ID,
  getCoreMlAsrModel,
} from "../src/lib/coreml-asr/constants.js";
import { modelHasNativeWordTimestamps } from "../src/lib/mlx-asr/aligner.js";
import { LOCAL_STT_PROVIDERS } from "../src/lib/streaming/local-providers.js";
import {
  getProvider,
  supportsSessionTransport,
  supportsStreaming,
} from "../src/lib/streaming/registry.js";
import { buildAsrVocabularyBias } from "../src/lib/vocabulary-bias.js";

describe("Core ML local ASR provider", () => {
  it("exposes the curated 3-model Core ML catalog", () => {
    expect(COREML_ASR_MODELS.map((m) => m.id)).toEqual([
      "cohere-2-nano-coreml",
      "parakeet-tdt-0.6b-v3-coreml",
      "cohere-2-full-coreml",
    ]);
    expect(getCoreMlAsrModel("cohere-2-nano-coreml")?.backend).toBe(
      "whispernotes",
    );
    expect(getCoreMlAsrModel("parakeet-tdt-0.6b-v3-coreml")?.backend).toBe(
      "fluidaudio",
    );
    expect(getCoreMlAsrModel("cohere-2-full-coreml")?.backend).toBe(
      "fluidaudio",
    );
  });

  it("registers local-coreml in provider registry and local providers set", () => {
    expect(LOCAL_STT_PROVIDERS.has(COREML_ASR_PROVIDER_ID)).toBe(true);
    const provider = getProvider(COREML_ASR_PROVIDER_ID);
    expect(provider).not.toBeNull();
    expect(provider?.providerId).toBe("local-coreml");
    expect(
      supportsStreaming(COREML_ASR_PROVIDER_ID, "cohere-2-nano-coreml"),
    ).toBe(false);
    expect(
      supportsSessionTransport(COREML_ASR_PROVIDER_ID, "cohere-2-nano-coreml"),
    ).toBe(true);
  });

  it("marks Core ML models with native word timestamps so the external aligner is skipped", () => {
    expect(
      modelHasNativeWordTimestamps(
        COREML_ASR_PROVIDER_ID,
        "local-coreml/cohere-2-nano-coreml",
      ),
    ).toBe(true);
    expect(
      modelHasNativeWordTimestamps(
        COREML_ASR_PROVIDER_ID,
        "local-coreml/cohere-2-full-coreml",
      ),
    ).toBe(true);
    expect(
      modelHasNativeWordTimestamps(
        COREML_ASR_PROVIDER_ID,
        "local-coreml/parakeet-tdt-0.6b-v3-coreml",
      ),
    ).toBe(true);
    expect(
      modelHasNativeWordTimestamps(COREML_ASR_PROVIDER_ID, "unknown-id"),
    ).toBe(false);
  });

  it("builds decode-time custom vocabulary bias only for Core ML models that support it", () => {
    expect(
      buildAsrVocabularyBias(
        COREML_ASR_PROVIDER_ID,
        "local-coreml/parakeet-tdt-0.6b-v3-coreml",
        ["Openstyle", "Core ML"],
      ),
    ).toEqual({
      kind: "coreml-vocab",
      terms: ["Openstyle", "Core ML"],
    });
    expect(
      buildAsrVocabularyBias(
        COREML_ASR_PROVIDER_ID,
        "local-coreml/cohere-2-nano-coreml",
        ["Openstyle", "Core ML"],
      ),
    ).toBeNull();
  });

  it("parses asr_transcript_mode with clean as default", () => {
    expect(DEFAULT_ASR_TRANSCRIPT_MODE).toBe("clean");
    expect(parseAsrTranscriptMode(undefined)).toBe("clean");
    expect(parseAsrTranscriptMode(null)).toBe("clean");
    expect(parseAsrTranscriptMode("clean")).toBe("clean");
    expect(parseAsrTranscriptMode("verbatim")).toBe("verbatim");
    expect(parseAsrTranscriptMode("invalid")).toBe("clean");
  });
});
