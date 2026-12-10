import { existsSync, rmSync } from "node:fs";
import { parseMeetingSttModel, SETTINGS_KEYS } from "@openstyle/validations";
import { readSetting } from "../db.js";
import { describeDownloadError } from "../disk.js";
import { downloadErrorSourceUrl } from "../download-guard.js";
import {
  type DefaultFallback,
  type DeleteBlocker,
  hasMeetingJobOfKind,
  releaseDeletedModel,
} from "../local-model-delete.js";
import type { MeetingJobKind } from "../meetings/job-registry.js";
import { hfRepoCacheDir } from "../mlx-asr/constants.js";
import {
  type ActiveMlxDownload,
  activeDownloadProgress,
  downloadHfSnapshot,
  ensureMlxRuntimeForDownload,
  isHfSnapshotPresent,
  type MlxModelDownloadState,
  newActiveMlxDownload,
} from "../mlx-asr/models.js";
import {
  cancelMlxRuntimeDownload,
  isMlxRuntimeInstallable,
} from "../mlx-asr/runtime.js";
import { getDefaultModels } from "../providers.js";
import {
  GIB,
  getMlxLlmModel,
  MLX_LLM_ALLOW_PATTERNS,
  MLX_LLM_MODELS,
  MLX_LLM_PROVIDER_ID,
  type MlxLlmModelDef,
} from "./constants.js";
import { computeMlxLlmFit, fitMachine, type MlxLlmFit } from "./fit.js";
import {
  getMlxLlmWorkerState,
  isMlxLlmWorkerBusy,
  mlxLlmSetupBlocker,
  mlxLlmWorkerOverride,
  stopMlxLlmWorker,
} from "./server.js";

// Downloads and status of the local LLM models (specs/local-mlx-llm.md 3.2).
// The weights go into the shared HF cache with the speech model code path.

export interface MlxLlmModelState extends MlxModelDownloadState {
  hfId: string;
  family: MlxLlmModelDef["family"];
  contextTokens: number;
  maxOutputTokens: number;
  recommended: boolean;
  /** How well the model fits this Mac (specs/llm-runtime-tuning.md 5). */
  fit: MlxLlmFit;
}

const activeDownloads = new Map<string, ActiveMlxDownload>();

const LOCAL_ASR_PROVIDERS = new Set(["local-mlx", "local-whisper"]);

/** The facts of this Mac that the fit label of every model uses. */
interface FitContext {
  ramBytes: number;
  gpuCapBytes: number | null;
  localAsr: boolean;
}

/**
 * A local ASR model is selected for dictation or for meetings, so its worker
 * uses memory next to the LLM worker.
 */
function isLocalAsrSelected(): boolean {
  try {
    const voice = getDefaultModels().voice;
    const meeting = parseMeetingSttModel(
      readSetting(SETTINGS_KEYS.meetingSttModel),
    );
    return (
      (voice != null && LOCAL_ASR_PROVIDERS.has(voice.provider)) ||
      (meeting != null && LOCAL_ASR_PROVIDERS.has(meeting.provider))
    );
  } catch {
    return false;
  }
}

function fitContext(): FitContext {
  const workerCap =
    getMlxLlmWorkerState().gpu?.maxRecommendedWorkingSetBytes ?? null;
  return { ...fitMachine(workerCap), localAsr: isLocalAsrSelected() };
}

/**
 * RAM-tier recommended local LLM id:
 * - 16 GiB+ Macs: SenseNova-Loop 9B (+ DFlash2) — runs well (~6.0 GiB peak, 87-90 tok/s)
 * - 8 GiB Macs:   Gemma 4 E2B — compact fallback that never shows "Won't fit"
 */
export function recommendedMlxLlmId(ramBytes: number): string {
  return ramBytes >= 16 * GIB
    ? "sensenova-loop-9b-4bit"
    : "gemma-4-e2b-qat-4bit";
}

function baseState(
  def: MlxLlmModelDef,
  ctx: FitContext,
): Omit<MlxLlmModelState, "status"> {
  const recId = recommendedMlxLlmId(ctx.ramBytes);
  return {
    model: def.id,
    hfId: def.hfId,
    displayName: def.displayName,
    family: def.family,
    sizeBytes: def.sizeBytes,
    contextTokens: def.contextTokens,
    maxOutputTokens: def.maxOutputTokens,
    recommended: def.id === recId,
    fit: computeMlxLlmFit({
      peakBytes: def.peakBytes,
      ramBytes: ctx.ramBytes,
      gpuCapBytes: ctx.gpuCapBytes,
      localAsr: ctx.localAsr,
      // Owner rule (2026-10-26): the compact fallback model always stays usable on 8 GB Macs.
      neverWontFit: def.recommended === true,
    }),
  };
}

export function isMlxLlmModelDownloaded(def: MlxLlmModelDef): boolean {
  return isHfSnapshotPresent(def.hfId);
}

export function getMlxLlmModelStatus(
  modelId: string,
  ctx: FitContext = fitContext(),
): MlxLlmModelState | null {
  const def = getMlxLlmModel(modelId);
  if (!def) return null;

  const active = activeDownloads.get(modelId);
  if (active?.error) {
    return {
      ...baseState(def, ctx),
      status: "error",
      error: active.error,
      errorSourceUrl: active.errorSourceUrl,
    };
  }
  if (active) {
    return {
      ...baseState(def, ctx),
      status: "downloading",
      phase: active.phase,
      downloadProgress: activeDownloadProgress(active),
    };
  }

  const blocker = mlxLlmSetupBlocker();
  if (blocker) {
    const canDownloadRuntime =
      isMlxRuntimeInstallable() &&
      (blocker.code === "no-runtime" || blocker.code === "deps-missing");
    return canDownloadRuntime
      ? { ...baseState(def, ctx), status: "not_downloaded" }
      : { ...baseState(def, ctx), status: "error", error: blocker.message };
  }

  return {
    ...baseState(def, ctx),
    status: isMlxLlmModelDownloaded(def) ? "ready" : "not_downloaded",
  };
}

export function getAllMlxLlmModelStatuses(): MlxLlmModelState[] {
  const ctx = fitContext();
  return MLX_LLM_MODELS.map((m) => getMlxLlmModelStatus(m.id, ctx)!);
}

export function clearMlxLlmDownloadError(modelId: string): void {
  if (activeDownloads.get(modelId)?.error) activeDownloads.delete(modelId);
}

export async function downloadMlxLlmModel(modelId: string): Promise<void> {
  const def = getMlxLlmModel(modelId);
  if (!def) throw new Error(`Unknown MLX LLM model: ${modelId}`);

  const existing = activeDownloads.get(modelId);
  if (existing && !existing.error) {
    throw new Error(`Model ${modelId} is already downloading`);
  }

  const active = newActiveMlxDownload();
  activeDownloads.set(modelId, active);

  // The LLM worker is the same managed runtime as the speech worker. An
  // operator worker override needs no runtime.
  if (!mlxLlmWorkerOverride()) await ensureMlxRuntimeForDownload(active);

  const needsMain = !isHfSnapshotPresent(def.hfId);
  const needsDraft =
    def.draftHfId != null && !isHfSnapshotPresent(def.draftHfId);
  if (!needsMain && !needsDraft) {
    activeDownloads.delete(modelId);
    return;
  }

  let currentRepo = def.hfId;
  try {
    if (needsMain) {
      await downloadHfSnapshot(active, def.hfId, {
        allowPatterns: MLX_LLM_ALLOW_PATTERNS,
      });
    }
    if (needsDraft && def.draftHfId) {
      currentRepo = def.draftHfId;
      await downloadHfSnapshot(active, def.draftHfId, {
        allowPatterns: MLX_LLM_ALLOW_PATTERNS,
      });
    }
    activeDownloads.delete(modelId);
  } catch (err) {
    if (active.controller.signal.aborted) {
      // A write in flight can recreate files after the cancel removed the dir.
      if (!activeDownloads.has(modelId)) {
        try {
          rmSync(hfRepoCacheDir(def.hfId), { recursive: true, force: true });
        } catch {}
        if (def.draftHfId) {
          try {
            rmSync(hfRepoCacheDir(def.draftHfId), {
              recursive: true,
              force: true,
            });
          } catch {}
        }
      } else if (activeDownloads.get(modelId) === active) {
        activeDownloads.delete(modelId);
      }
      return;
    }
    active.error = describeDownloadError(err);
    active.errorSourceUrl = downloadErrorSourceUrl(
      err,
      `https://huggingface.co/${currentRepo}`,
    );
    throw err;
  }
}

export function cancelMlxLlmDownload(modelId: string): boolean {
  const active = activeDownloads.get(modelId);
  if (!active) return false;
  if (active.phase === "building_binary") cancelMlxRuntimeDownload();
  active.controller.abort();
  const def = getMlxLlmModel(modelId);
  if (active.phase === "downloading_model" && def) {
    try {
      rmSync(hfRepoCacheDir(def.hfId), { recursive: true, force: true });
    } catch {}
    if (def.draftHfId) {
      try {
        rmSync(hfRepoCacheDir(def.draftHfId), { recursive: true, force: true });
      } catch {}
    }
  }
  activeDownloads.delete(modelId);
  return true;
}

const LLM_JOB_KINDS: ReadonlySet<MeetingJobKind> = new Set([
  "summarize",
  "enhance",
]);

/**
 * Why `modelId` cannot be deleted now, or null. A download must be
 * cancelled first. A model is in use while the worker holds it and a request
 * or a meeting Enhance or Summarize job runs.
 */
export function mlxLlmDeleteBlocker(modelId: string): DeleteBlocker | null {
  const active = activeDownloads.get(modelId);
  if (active && !active.error) return "downloading";
  if (
    getMlxLlmWorkerState(modelId).model === modelId &&
    (isMlxLlmWorkerBusy(modelId) || hasMeetingJobOfKind(LLM_JOB_KINDS))
  ) {
    return "in_use";
  }
  return null;
}

/**
 * The recommended model becomes the default after a delete of the default,
 * when it is on disk and is not the deleted model.
 */
function llmFallbackFor(modelId: string): DefaultFallback | null {
  const recId = recommendedMlxLlmId(fitContext().ramBytes);
  const candidates = [
    getMlxLlmModel(recId),
    MLX_LLM_MODELS.find((m) => m.recommended),
  ];
  for (const def of candidates) {
    if (def && def.id !== modelId && isMlxLlmModelDownloaded(def)) {
      return {
        provider: MLX_LLM_PROVIDER_ID,
        modelId: `${MLX_LLM_PROVIDER_ID}/${def.id}`,
        modelName: def.displayName,
      };
    }
  }
  return null;
}

export async function deleteMlxLlmModel(modelId: string): Promise<boolean> {
  const def = getMlxLlmModel(modelId);
  if (!def) return false;

  cancelMlxLlmDownload(modelId);
  // Unload the model before its files go, so no worker holds deleted files.
  await stopMlxLlmWorker(modelId).catch(() => {});

  const dir = hfRepoCacheDir(def.hfId);
  const existed = existsSync(dir);
  try {
    rmSync(dir, { recursive: true, force: true });
    if (def.draftHfId) {
      rmSync(hfRepoCacheDir(def.draftHfId), { recursive: true, force: true });
    }
  } catch {
    return false;
  }

  releaseDeletedModel({
    type: "llm",
    provider: MLX_LLM_PROVIDER_ID,
    modelId: `${MLX_LLM_PROVIDER_ID}/${modelId}`,
    fallback: llmFallbackFor(modelId),
  });
  return existed;
}
