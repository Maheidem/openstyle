import { existsSync } from "node:fs";
import { join } from "node:path";
import {
  COREML_UNSUPPORTED_PLATFORM_REASON,
  isCoreMlAsrPlatformSupported,
} from "./constants.js";

/**
 * Candidate-list binary resolver (mirrors `fluidAudioBinaryCandidates` in
 * `lib/meetings/diarize.ts` — never branch on `process.resourcesPath`
 * truthiness, which is always defined in Electron dev mode).
 */
export function coreMlAsrBinaryCandidates(): string[] {
  const candidates: string[] = [];
  if (process.env.OPENSTYLE_COREML_ASR_BIN) {
    candidates.push(process.env.OPENSTYLE_COREML_ASR_BIN);
  }
  const proc = process as NodeJS.Process & { resourcesPath?: string };
  if (proc.resourcesPath) {
    candidates.push(join(proc.resourcesPath, "bin", "coreml-asr"));
  }
  candidates.push(
    join(
      process.cwd(),
      "resources",
      "bin",
      `${process.platform}-${process.arch}`,
      "coreml-asr",
    ),
    join(
      process.cwd(),
      "apps",
      "electron",
      "resources",
      "bin",
      `${process.platform}-${process.arch}`,
      "coreml-asr",
    ),
  );
  return candidates;
}

export function getCoreMlAsrBinaryPath(): string | null {
  return coreMlAsrBinaryCandidates().find(existsSync) ?? null;
}

export function canRunCoreMlAsr(): boolean {
  return isCoreMlAsrPlatformSupported() && getCoreMlAsrBinaryPath() !== null;
}

export function describeCoreMlSetupBlocker(): string | null {
  if (!isCoreMlAsrPlatformSupported()) {
    return COREML_UNSUPPORTED_PLATFORM_REASON;
  }
  if (!getCoreMlAsrBinaryPath()) {
    return "Core ML speech worker binary (coreml-asr) is missing. Run pnpm compile:native to build it.";
  }
  return null;
}
