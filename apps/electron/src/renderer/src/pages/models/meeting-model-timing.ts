import { parseMeetingSttModel } from "@openstyle/validations";

/**
 * True when the effective meeting transcription model (`meeting_stt_model`
 * override or `defaultVoice`) generates word timestamps natively (e.g.
 * Cohere Transcribe 2.0), so the external `Qwen3-ForcedAligner` helper is not
 * needed.
 */
export function meetingModelUsesNativeWordTiming(input: {
  meetingSttValue: string | undefined;
  defaultVoice?: { provider: string; model_id: string };
  mlxModelDefs?: ReadonlyArray<{ id: string; family: string }>;
  coremlModelDefs?: ReadonlyArray<{
    id: string;
    nativeWordTimestamps?: boolean;
  }>;
}): boolean {
  const stored = parseMeetingSttModel(input.meetingSttValue);
  const effective = stored
    ? { provider: stored.provider, modelId: stored.modelId }
    : input.defaultVoice
      ? {
          provider: input.defaultVoice.provider,
          modelId: input.defaultVoice.model_id,
        }
      : null;
  if (!effective) return false;
  if (effective.provider === "local-coreml") {
    const bareId = effective.modelId.startsWith("local-coreml/")
      ? effective.modelId.slice("local-coreml/".length)
      : effective.modelId;
    return (
      input.coremlModelDefs?.find((m) => m.id === bareId)
        ?.nativeWordTimestamps === true
    );
  }
  if (effective.provider !== "local-mlx") return false;
  const bareId = effective.modelId.startsWith("local-mlx/")
    ? effective.modelId.slice("local-mlx/".length)
    : effective.modelId;
  return (
    input.mlxModelDefs?.find((m) => m.id === bareId)?.family === "cohere-asr-v2"
  );
}
