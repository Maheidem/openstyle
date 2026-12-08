import { ISO_LANGUAGE_NAMES, toIsoLanguage } from "../language.js";
import { getMlxAsrModel } from "./constants.js";

const QWEN3_LANGUAGE_NAMES = new Set([
  "Chinese",
  "English",
  "Cantonese",
  "Arabic",
  "German",
  "French",
  "Spanish",
  "Portuguese",
  "Indonesian",
  "Italian",
  "Korean",
  "Russian",
  "Thai",
  "Vietnamese",
  "Japanese",
  "Turkish",
  "Hindi",
  "Malay",
  "Dutch",
  "Swedish",
  "Danish",
  "Finnish",
  "Polish",
  "Czech",
  "Filipino",
  "Persian",
  "Greek",
  "Romanian",
  "Hungarian",
  "Macedonian",
]);

/** ISO-639-1 codes accepted by `cohere_asr_v2` in mlx-audio 0.6.10. */
const COHERE_ASR_V2_LANGUAGE_CODES = [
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

const COHERE_ASR_V2_LANGUAGES = new Set<string>(COHERE_ASR_V2_LANGUAGE_CODES);

export function resolveMlxLanguage(
  modelId: string,
  language: string | undefined,
): string | undefined {
  if (!language || language === "auto") return undefined;
  const family = getMlxAsrModel(modelId)?.family;
  if (family === "qwen3-asr") {
    const name = ISO_LANGUAGE_NAMES[language];
    return name && QWEN3_LANGUAGE_NAMES.has(name) ? name : undefined;
  }
  if (family === "cohere-asr-v2") {
    const iso = toIsoLanguage(language);
    return iso && COHERE_ASR_V2_LANGUAGES.has(iso) ? iso : undefined;
  }
  return language;
}

/**
 * The ISO codes of the languages that Qwen3 ASR covers: the codes of the app
 * language table whose name is in the Qwen3 set. The onboarding rule for the
 * voice model reads this list.
 */
export function qwen3LanguageCodes(): string[] {
  return Object.entries(ISO_LANGUAGE_NAMES)
    .filter(([, name]) => QWEN3_LANGUAGE_NAMES.has(name))
    .map(([code]) => code);
}

/** ISO-639-1 codes supported by Cohere Transcribe 2 models. */
export function cohereAsrV2LanguageCodes(): string[] {
  return [...COHERE_ASR_V2_LANGUAGE_CODES];
}

/** Language list for families with a fixed language set, else undefined. */
export function mlxFamilyLanguageCodes(family: string): string[] | undefined {
  if (family === "qwen3-asr") return qwen3LanguageCodes();
  if (family === "cohere-asr-v2") return cohereAsrV2LanguageCodes();
  return undefined;
}
