import { z } from "zod/v3";

/**
 * Native ASR transcript mode for models that expose a built-in clean vs
 * verbatim switch (e.g. Cohere Transcribe 2 `<|clean|>` / `<|verbatim|>`).
 *
 * - `"clean"` (default): model removes speech disfluencies/fillers natively
 *   with zero extra latency or LLM pass.
 * - `"verbatim"`: literal word-for-word transcript including fillers.
 */
export const asrTranscriptModeSchema = z.enum(["clean", "verbatim"]);

export type AsrTranscriptMode = z.infer<typeof asrTranscriptModeSchema>;

export const DEFAULT_ASR_TRANSCRIPT_MODE: AsrTranscriptMode = "clean";

export function parseAsrTranscriptMode(
  value: string | null | undefined,
): AsrTranscriptMode {
  const parsed = asrTranscriptModeSchema.safeParse(value);
  return parsed.success ? parsed.data : DEFAULT_ASR_TRANSCRIPT_MODE;
}
