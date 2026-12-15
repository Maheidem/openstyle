import { describe, expect, it } from "vitest";
import { meetingModelUsesNativeWordTiming } from "./meeting-model-timing";

const DEFS = [
  { id: "qwen3-1.7b-8bit", family: "qwen3-asr" },
  { id: "parakeet-tdt-0.6b-v3", family: "parakeet" },
  { id: "cohere-transcribe-2.0-nano-8bit", family: "cohere-asr-v2" },
  { id: "cohere-transcribe-2.0-8bit", family: "cohere-asr-v2" },
  { id: "custom-cohere-v2", family: "cohere-asr-v2" },
];

describe("meetingModelUsesNativeWordTiming", () => {
  it("returns true when Same as dictation uses Cohere Transcribe 2.0", () => {
    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: undefined,
        defaultVoice: {
          provider: "local-mlx",
          model_id: "local-mlx/cohere-transcribe-2.0-8bit",
        },
        mlxModelDefs: DEFS,
      }),
    ).toBe(true);

    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: "",
        defaultVoice: {
          provider: "local-mlx",
          model_id: "cohere-transcribe-2.0-nano-8bit",
        },
        mlxModelDefs: DEFS,
      }),
    ).toBe(true);
  });

  it("returns true when meeting_stt_model explicitly picks Cohere or a custom cohere-asr-v2 model", () => {
    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: JSON.stringify({
          provider: "local-mlx",
          model_id: "local-mlx/cohere-transcribe-2.0-8bit",
          model_name: "Cohere Transcribe 2",
        }),
        defaultVoice: {
          provider: "local-mlx",
          model_id: "local-mlx/qwen3-1.7b-8bit",
        },
        mlxModelDefs: DEFS,
      }),
    ).toBe(true);

    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: JSON.stringify({
          provider: "local-mlx",
          model_id: "local-mlx/custom-cohere-v2",
          model_name: "Custom Cohere",
        }),
        mlxModelDefs: DEFS,
      }),
    ).toBe(true);
  });

  it("returns false for Qwen3, Parakeet, cloud, or when definitions are absent", () => {
    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: "",
        defaultVoice: {
          provider: "local-mlx",
          model_id: "local-mlx/qwen3-1.7b-8bit",
        },
        mlxModelDefs: DEFS,
      }),
    ).toBe(false);

    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: JSON.stringify({
          provider: "openai",
          model_id: "gpt-4o-transcribe",
          model_name: "GPT-4o Transcribe",
        }),
        defaultVoice: {
          provider: "local-mlx",
          model_id: "local-mlx/cohere-transcribe-2.0-8bit",
        },
        mlxModelDefs: DEFS,
      }),
    ).toBe(false);

    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: undefined,
        defaultVoice: {
          provider: "local-mlx",
          model_id: "local-mlx/cohere-transcribe-2.0-8bit",
        },
        mlxModelDefs: undefined,
      }),
    ).toBe(false);
  });

  it("returns true for local-coreml models that declare nativeWordTimestamps", () => {
    const coremlDefs = [
      { id: "cohere-2-nano-coreml", nativeWordTimestamps: true },
      { id: "parakeet-tdt-0.6b-v3-coreml", nativeWordTimestamps: true },
    ];
    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: undefined,
        defaultVoice: {
          provider: "local-coreml",
          model_id: "local-coreml/cohere-2-nano-coreml",
        },
        coremlModelDefs: coremlDefs,
      }),
    ).toBe(true);
    expect(
      meetingModelUsesNativeWordTiming({
        meetingSttValue: JSON.stringify({
          provider: "local-coreml",
          model_id: "local-coreml/parakeet-tdt-0.6b-v3-coreml",
          model_name: "Parakeet v3",
        }),
        coremlModelDefs: coremlDefs,
      }),
    ).toBe(true);
  });
});
