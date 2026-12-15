import { release } from "node:os";
import { modelCacheDir } from "../model-cache.js";

export const COREML_ASR_PROVIDER_ID = "local-coreml";
export const COREML_ASR_PROVIDER_NAME = "Local Core ML";

export const COREML_UNSUPPORTED_PLATFORM_REASON =
  "Local Core ML speech models require macOS 15 or newer on Apple Silicon (M1 or newer).";

export type CoreMlBackend = "whispernotes" | "fluidaudio";

export interface CoreMlAsrModelDef {
  id: string;
  hfId: string;
  /** Optional subfolder inside the HF repo (e.g. "f16" for Cohere 2 Full). */
  hfSubfolder?: string;
  backend: CoreMlBackend;
  family: "cohere-asr-v2" | "parakeet";
  displayName: string;
  sizeBytes: number;
  ramRequired: string;
  speed: string;
  quality: string;
  quantized: boolean;
  /** True when the model produces word-level timestamps directly (no aligner needed). */
  nativeWordTimestamps: boolean;
  /** True when omitting language lets the model auto-detect it. */
  supportsAutoLanguage: boolean;
  /** True when decode-time custom vocabulary terms are supported. */
  supportsCustomVocab: boolean;
  /** Supported ISO-639-1 language codes (undefined = open/all). */
  languages?: readonly string[];
  /** For FluidAudio HF repos: exact prefixes/files to fetch instead of the whole repo. */
  hfIncludePrefixes?: readonly string[];
  hfIncludeFiles?: readonly string[];
}

/** ISO-639-1 codes supported by Cohere Transcribe 2 models. */
export const COREML_COHERE_LANGUAGES = [
  "ar",
  "de",
  "el",
  "en",
  "es",
  "fr",
  "it",
  "ja",
  "ko",
  "nl",
  "pl",
  "pt",
  "vi",
  "zh",
] as const;

/** 25 European languages supported by NVIDIA Parakeet TDT 0.6B v3. */
export const COREML_PARAKEET_V3_LANGUAGES = [
  "bg",
  "hr",
  "cs",
  "da",
  "nl",
  "en",
  "et",
  "fi",
  "fr",
  "de",
  "el",
  "hu",
  "it",
  "lv",
  "lt",
  "mt",
  "pl",
  "pt",
  "ro",
  "sk",
  "sl",
  "es",
  "sv",
  "ru",
  "uk",
] as const;

/** Pinned SHA-256 of whispernotes/cohere-transcribe-2-nano-coreml weights archive. */
export const WHISPERNOTES_NANO_WEIGHTS_SHA256 =
  "978146f4df1c52f6ea76775f37abbeb07a6067a3c899604d73b495ec64ad60cd";

/**
 * macOS 15 Sequoia corresponds to Darwin kernel 24.x (macOS 14 = 23.x).
 * Core ML multi-function MLProgram graphs (`Frontier.mlpackage`) and the
 * `coreml-asr` SwiftPM target require macOS 15+ on Apple Silicon.
 */
export function isCoreMlAsrPlatformSupported(): boolean {
  if (process.platform !== "darwin" || process.arch !== "arm64") {
    return false;
  }
  const darwinMajor = Number(release().split(".")[0]);
  return Number.isFinite(darwinMajor) && darwinMajor >= 24;
}

export const COREML_ASR_MODELS: CoreMlAsrModelDef[] = [
  {
    id: "cohere-2-nano-coreml",
    hfId: "whispernotes/cohere-transcribe-2-nano-coreml",
    backend: "whispernotes",
    family: "cohere-asr-v2",
    displayName: "Cohere Transcribe 2 Nano",
    sizeBytes: 519_600_000,
    ramRequired: "~0.2 GB",
    speed: "Ultra Fast",
    quality: "High",
    quantized: true,
    nativeWordTimestamps: true,
    supportsAutoLanguage: false,
    supportsCustomVocab: false,
    languages: COREML_COHERE_LANGUAGES,
  },
  {
    id: "parakeet-tdt-0.6b-v3-coreml",
    hfId: "FluidInference/parakeet-tdt-0.6b-v3-coreml",
    backend: "fluidaudio",
    family: "parakeet",
    displayName: "Parakeet v3",
    sizeBytes: 650_000_000,
    ramRequired: "~0.2 GB",
    speed: "Ultra Fast",
    quality: "High",
    quantized: true,
    nativeWordTimestamps: true,
    supportsAutoLanguage: true,
    supportsCustomVocab: true,
    languages: COREML_PARAKEET_V3_LANGUAGES,
  },
  {
    id: "cohere-2-full-coreml",
    hfId: "FluidInference/cohere-transcribe-2.0-coreml",
    hfSubfolder: "f16",
    backend: "fluidaudio",
    family: "cohere-asr-v2",
    displayName: "Cohere Transcribe 2",
    sizeBytes: 4_340_000_000,
    ramRequired: "~4.5 GB",
    speed: "Fast",
    quality: "Best",
    quantized: false,
    nativeWordTimestamps: true,
    supportsAutoLanguage: true,
    supportsCustomVocab: false,
    languages: COREML_COHERE_LANGUAGES,
    hfIncludePrefixes: [
      "f16/cohere_encoder_v3.mlmodelc/",
      "f16/cohere_decoder_cache_external_v4.mlmodelc/",
      "f16/cohere_alignment_head.mlmodelc/",
    ],
    hfIncludeFiles: ["f16/alignment_tokenizer.json", "f16/vocab.json"],
  },
];

export function getCoreMlAsrModel(id: string): CoreMlAsrModelDef | undefined {
  return COREML_ASR_MODELS.find((m) => m.id === id);
}

export function getCoreMlCacheDir(): string {
  return modelCacheDir("coreml-asr");
}

export function getCoreMlModelDir(id: string): string {
  return modelCacheDir("coreml-asr", id);
}
