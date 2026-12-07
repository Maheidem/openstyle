import { normalizeLanguageList } from "@openstyle/validations";
import { describe, expect, it } from "vitest";
import { getDb } from "../src/lib/db.js";
import { insertCustomModel } from "../src/lib/mlx-asr/custom-models.js";
import {
  cohereAsrV2LanguageCodes,
  resolveMlxLanguage,
} from "../src/lib/mlx-asr/language.js";
import { aiSdkProviderOptions } from "../src/lib/streaming/utils.js";

describe("normalizeLanguageList", () => {
  it("passes ISO codes through (lowercased, trimmed)", () => {
    expect(normalizeLanguageList(["en", "UK"])).toEqual(["en", "uk"]);
    expect(normalizeLanguageList([" es "])).toEqual(["es"]);
  });

  it("drops auto, empty, and dedupes (order-preserving)", () => {
    expect(normalizeLanguageList(["auto", "en", "", "EN"])).toEqual(["en"]);
    expect(normalizeLanguageList([])).toEqual([]);
    expect(normalizeLanguageList(null)).toEqual([]);
    expect(normalizeLanguageList(undefined)).toEqual([]);
  });

  it("caps the list at five languages", () => {
    expect(normalizeLanguageList(["a", "b", "c", "d", "e", "f", "g"])).toEqual([
      "a",
      "b",
      "c",
      "d",
      "e",
    ]);
  });
});

describe("aiSdkProviderOptions", () => {
  it("sends language for openai", () => {
    expect(aiSdkProviderOptions("openai", "es", null)).toEqual({
      openai: { language: "es" },
    });
  });

  it("sends language for groq", () => {
    expect(aiSdkProviderOptions("groq", "fr", null)).toEqual({
      groq: { language: "fr" },
    });
  });

  it("sends languageCode for elevenlabs", () => {
    expect(aiSdkProviderOptions("elevenlabs", "de", null)).toEqual({
      elevenlabs: { languageCode: "de" },
    });
  });

  it("merges language with prompt bias", () => {
    expect(
      aiSdkProviderOptions("openai", "en", {
        kind: "prompt",
        text: "Terms: Openstyle.",
      }),
    ).toEqual({
      openai: { prompt: "Terms: Openstyle.", language: "en" },
    });
  });

  it("returns bias options alone when language is unset", () => {
    expect(
      aiSdkProviderOptions("groq", undefined, {
        kind: "prompt",
        text: "Terms: Openstyle.",
      }),
    ).toEqual({
      groq: { prompt: "Terms: Openstyle." },
    });
  });

  it("returns undefined when there is nothing to send", () => {
    expect(aiSdkProviderOptions("openai", undefined, null)).toBeUndefined();
    expect(aiSdkProviderOptions("openai", "auto", null)).toBeUndefined();
  });
});

describe("resolveMlxLanguage", () => {
  it("maps ISO codes to Qwen3 language names", () => {
    expect(resolveMlxLanguage("qwen3-0.6b-8bit", "en")).toBe("English");
    expect(resolveMlxLanguage("qwen3-1.7b-8bit", "zh")).toBe("Chinese");
    expect(resolveMlxLanguage("qwen3-0.6b-8bit", "sv")).toBe("Swedish");
  });

  it("drops languages Qwen3 does not support", () => {
    expect(resolveMlxLanguage("qwen3-0.6b-8bit", "uk")).toBeUndefined();
    expect(resolveMlxLanguage("qwen3-0.6b-8bit", "no")).toBeUndefined();
  });

  it("drops auto and missing values", () => {
    expect(resolveMlxLanguage("qwen3-0.6b-8bit", "auto")).toBeUndefined();
    expect(resolveMlxLanguage("qwen3-0.6b-8bit", undefined)).toBeUndefined();
  });

  it("passes ISO codes through for non-qwen3 models", () => {
    expect(resolveMlxLanguage("parakeet-tdt-0.6b-v3", "fr")).toBe("fr");
    expect(resolveMlxLanguage("parakeet-tdt-0.6b-v3", "auto")).toBeUndefined();
  });

  it("normalizes and filters languages for Cohere Transcribe 2 models", () => {
    expect(cohereAsrV2LanguageCodes()).toHaveLength(14);
    expect(resolveMlxLanguage("cohere-transcribe-2.0-8bit", "pt")).toBe("pt");
    expect(resolveMlxLanguage("cohere-transcribe-2.0-nano-8bit", "pt-BR")).toBe(
      "pt",
    );
    expect(resolveMlxLanguage("cohere-transcribe-2.0-8bit", "Portuguese")).toBe(
      "pt",
    );
    expect(resolveMlxLanguage("cohere-transcribe-2.0-8bit", "zh-CN")).toBe(
      "zh",
    );
    expect(
      resolveMlxLanguage("cohere-transcribe-2.0-8bit", "uk"),
    ).toBeUndefined();
    expect(
      resolveMlxLanguage("cohere-transcribe-2.0-8bit", "ru"),
    ).toBeUndefined();
    expect(
      resolveMlxLanguage("cohere-transcribe-2.0-8bit", "auto"),
    ).toBeUndefined();
  });

  it("treats a custom model by its stored family", () => {
    getDb().exec("DELETE FROM custom_mlx_models");
    const add = (hfId: string, family: string) =>
      insertCustomModel({
        hfId,
        family,
        modelType: null,
        totalBytes: 1,
        revision: "r",
        files: [],
      });

    const qwen = add("someone/qwen3-asr-custom", "qwen3-asr");
    const whisper = add("someone/whisper-custom", "whisper");

    expect(resolveMlxLanguage(qwen, "en")).toBe("English");
    expect(resolveMlxLanguage(qwen, "uk")).toBeUndefined();
    expect(resolveMlxLanguage(whisper, "en")).toBe("en");
  });
});

describe("OpenAI models with a languages list", () => {
  it("does not send the single language field to gpt-transcribe", () => {
    expect(
      aiSdkProviderOptions("openai", "es", null, "gpt-transcribe"),
    ).toBeUndefined();
    expect(
      aiSdkProviderOptions("openai", "es", null, "openai/gpt-live-transcribe"),
    ).toBeUndefined();
  });

  it("keeps the language field for the older models and the prompt for all", () => {
    expect(
      aiSdkProviderOptions("openai", "es", null, "gpt-4o-transcribe"),
    ).toEqual({ openai: { language: "es" } });
    expect(
      aiSdkProviderOptions(
        "openai",
        "es",
        { kind: "prompt", text: "Openstyle" },
        "gpt-transcribe",
      ),
    ).toEqual({ openai: { prompt: "Openstyle" } });
  });
});
