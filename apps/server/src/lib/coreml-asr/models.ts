import { execFile as execFileCb } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  createReadStream,
  createWriteStream,
  existsSync,
  mkdirSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { createAppLogger, errorMessage } from "@openstyle/utils";
import { isDictationActive } from "../dictation-activity.js";
import {
  assertEnoughDiskSpace,
  DOWNLOAD_FREE_BUFFER_BYTES,
  describeDownloadError,
} from "../disk.js";
import {
  assertNotProxyPage,
  downloadErrorSourceUrl,
} from "../download-guard.js";
import {
  type DefaultFallback,
  type DeleteBlocker,
  hasMeetingJobOfKind,
  releaseDeletedModel,
} from "../local-model-delete.js";
import type { MeetingJobKind } from "../meetings/job-registry.js";
import { getCoreMlAsrBinaryPath } from "./binary.js";
import {
  COREML_ASR_MODELS,
  COREML_ASR_PROVIDER_ID,
  type CoreMlAsrModelDef,
  getCoreMlCacheDir,
  getCoreMlModelDir,
  WHISPERNOTES_NANO_WEIGHTS_SHA256,
} from "./constants.js";
import { getCoreMlAsrWorkerState, stopCoreMlServer } from "./server.js";

const execFile = promisify(execFileCb);
const log = createAppLogger("coreml-asr");

export type CoreMlDownloadStatus =
  | "not_downloaded"
  | "downloading"
  | "verifying"
  | "ready"
  | "error";

export type CoreMlDownloadPhase = "building_binary" | "downloading_model";

export interface CoreMlModelDownloadState {
  model: string;
  sizeBytes: number;
  displayName: string;
  status: CoreMlDownloadStatus;
  phase?: CoreMlDownloadPhase;
  downloadProgress?: {
    bytesDownloaded: number;
    bytesTotal: number;
    percent: number;
    speedBps: number;
  };
  error?: string;
  errorSourceUrl?: string;
}

interface ActiveDownload {
  controller: AbortController;
  status: "downloading" | "verifying" | "error";
  phase: CoreMlDownloadPhase;
  bytesDownloaded: number;
  bytesTotal: number;
  speedBps: number;
  lastUpdate: number;
  lastBytes: number;
  error?: string;
  errorSourceUrl?: string;
}

const READY_MARKER = ".ready.json";
const activeDownloads = new Map<string, ActiveDownload>();

export function isCoreMlModelDownloaded(def: CoreMlAsrModelDef): boolean {
  const dir = getCoreMlModelDir(def.id);
  if (!existsSync(join(dir, READY_MARKER))) return false;
  if (def.backend === "whispernotes") {
    return (
      existsSync(join(dir, "profile.txt")) &&
      existsSync(join(dir, "data", "model", "CohereEncoder.mlmodelc")) &&
      existsSync(
        join(dir, "compare", "twin", "search", "inputs", "Frontier.mlmodelc"),
      )
    );
  }
  if (def.family === "cohere-asr-v2") {
    return (
      existsSync(join(dir, "cohere_encoder_v3.mlmodelc")) &&
      existsSync(join(dir, "cohere_decoder_cache_external_v4.mlmodelc")) &&
      existsSync(join(dir, "vocab.json"))
    );
  }
  // Parakeet TDT v3
  return (
    existsSync(join(dir, "Encoder.mlmodelc")) ||
    existsSync(join(dir, "Preprocessor.mlmodelc"))
  );
}

export function getCoreMlModelStatus(
  modelId: string,
): CoreMlModelDownloadState | null {
  const def = COREML_ASR_MODELS.find((m) => m.id === modelId);
  if (!def) return null;

  const active = activeDownloads.get(modelId);
  if (active) {
    if (active.status === "error") {
      return {
        model: def.id,
        sizeBytes: def.sizeBytes,
        displayName: def.displayName,
        status: "error",
        error: active.error ?? "Download failed",
        ...(active.errorSourceUrl
          ? { errorSourceUrl: active.errorSourceUrl }
          : {}),
      };
    }
    const percent =
      active.bytesTotal > 0
        ? Math.min(
            99,
            Math.round((active.bytesDownloaded / active.bytesTotal) * 100),
          )
        : 0;
    return {
      model: def.id,
      sizeBytes: def.sizeBytes,
      displayName: def.displayName,
      status: active.status,
      phase: active.phase,
      downloadProgress: {
        bytesDownloaded: active.bytesDownloaded,
        bytesTotal: active.bytesTotal,
        percent,
        speedBps: active.speedBps,
      },
    };
  }

  return {
    model: def.id,
    sizeBytes: def.sizeBytes,
    displayName: def.displayName,
    status: isCoreMlModelDownloaded(def) ? "ready" : "not_downloaded",
  };
}

export function getAllCoreMlModelStatuses(): CoreMlModelDownloadState[] {
  return COREML_ASR_MODELS.map(
    (m) => getCoreMlModelStatus(m.id) as CoreMlModelDownloadState,
  );
}

export function clearCoreMlDownloadError(modelId: string): void {
  const cur = activeDownloads.get(modelId);
  if (cur?.status === "error") {
    activeDownloads.delete(modelId);
  }
}

export function cancelCoreMlDownload(modelId: string): boolean {
  const active = activeDownloads.get(modelId);
  if (!active || active.status === "error") return false;
  active.controller.abort();
  activeDownloads.delete(modelId);
  rmSync(`${getCoreMlModelDir(modelId)}.tmp`, { recursive: true, force: true });
  return true;
}

const MEETING_ASR_JOBS: ReadonlySet<MeetingJobKind> = new Set([
  "transcribe",
  "retry-failed",
]);

export function coremlDeleteBlocker(modelId: string): DeleteBlocker | null {
  const active = activeDownloads.get(modelId);
  if (active && active.status !== "error") return "downloading";
  const worker = getCoreMlAsrWorkerState();
  if (
    worker.model === modelId &&
    (isDictationActive() || hasMeetingJobOfKind(MEETING_ASR_JOBS))
  ) {
    return "in_use";
  }
  return null;
}

function pickFallbackCoreMlModel(excludingId: string): DefaultFallback | null {
  for (const def of COREML_ASR_MODELS) {
    if (def.id === excludingId) continue;
    if (isCoreMlModelDownloaded(def)) {
      return {
        provider: COREML_ASR_PROVIDER_ID,
        modelId: `${COREML_ASR_PROVIDER_ID}/${def.id}`,
        modelName: def.displayName,
      };
    }
  }
  return null;
}

export function deleteCoreMlModel(modelId: string): boolean {
  const def = COREML_ASR_MODELS.find((m) => m.id === modelId);
  if (!def) return false;
  const worker = getCoreMlAsrWorkerState();
  if (worker.model === modelId) {
    void stopCoreMlServer();
  }
  const dir = getCoreMlModelDir(modelId);
  const existed = existsSync(dir);
  rmSync(dir, { recursive: true, force: true });
  rmSync(`${dir}.tmp`, { recursive: true, force: true });
  activeDownloads.delete(modelId);
  releaseDeletedModel({
    type: "voice",
    provider: COREML_ASR_PROVIDER_ID,
    modelId: `${COREML_ASR_PROVIDER_ID}/${modelId}`,
    fallback: pickFallbackCoreMlModel(modelId),
  });
  return existed;
}

async function sha256File(filePath: string): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const hash = createHash("sha256");
    const stream = createReadStream(filePath);
    stream.on("data", (chunk) => hash.update(chunk));
    stream.on("end", () => resolve(hash.digest("hex")));
    stream.on("error", reject);
  });
}

async function streamDownloadFile(
  url: string,
  destPath: string,
  expectedBytes: number,
  state: ActiveDownload,
  onDelta: (delta: number) => void,
): Promise<void> {
  mkdirSync(dirname(destPath), { recursive: true });
  const res = await fetch(url, { signal: state.controller.signal });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} downloading ${url}`);
  }
  assertNotProxyPage(res, url, expectedBytes);
  if (!res.body) {
    throw new Error(`Empty response body for ${url}`);
  }

  const out = createWriteStream(destPath);
  const reader = res.body.getReader();
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value) continue;
      onDelta(value.byteLength);
      if (!out.write(value)) {
        await new Promise<void>((r) => out.once("drain", r));
      }
    }
    await new Promise<void>((resolve, reject) => {
      out.end(() => resolve());
      out.on("error", reject);
    });
  } catch (err) {
    out.destroy();
    throw err;
  }
}

async function downloadWhisperNotesNano(
  def: CoreMlAsrModelDef,
  tmpDir: string,
  finalDir: string,
  state: ActiveDownload,
): Promise<void> {
  const binPath = getCoreMlAsrBinaryPath();
  if (!binPath) {
    throw new Error("Core ML speech worker binary (coreml-asr) not found.");
  }

  const baseUrl = `https://huggingface.co/${def.hfId}/resolve/main`;
  const weightsZip = join(tmpDir, "cohere-transcribe-2-nano-coreml.zip");
  const runtimeZip = join(tmpDir, "nano-runtime.zip");

  const updateProgress = (delta: number) => {
    state.bytesDownloaded += delta;
    const now = Date.now();
    const dt = (now - state.lastUpdate) / 1000;
    if (dt >= 0.4) {
      state.speedBps = Math.round(
        (state.bytesDownloaded - state.lastBytes) / dt,
      );
      state.lastUpdate = now;
      state.lastBytes = state.bytesDownloaded;
    }
  };

  await streamDownloadFile(
    `${baseUrl}/nano-runtime.zip`,
    runtimeZip,
    800_000,
    state,
    updateProgress,
  );
  await streamDownloadFile(
    `${baseUrl}/cohere-transcribe-2-nano-coreml.zip`,
    weightsZip,
    518_800_000,
    state,
    updateProgress,
  );

  // Verify SHA-256 and compile `.mlpackage` -> `.mlmodelc` on-device (no Xcode).
  state.status = "verifying";
  state.phase = "building_binary";

  const actualHash = await sha256File(weightsZip);
  if (actualHash !== WHISPERNOTES_NANO_WEIGHTS_SHA256) {
    throw new Error(
      `SHA-256 mismatch on ${def.id} weights (got ${actualHash.slice(0, 12)}…)`,
    );
  }

  const extractDir = join(tmpDir, "extract");
  const runtimeExtractDir = join(tmpDir, "runtime-extract");
  const compiledDir = join(tmpDir, "compiled");
  mkdirSync(extractDir, { recursive: true });
  mkdirSync(runtimeExtractDir, { recursive: true });

  await execFile("/usr/bin/unzip", ["-q", weightsZip, "-d", extractDir], {
    signal: state.controller.signal,
  });
  await execFile(
    "/usr/bin/unzip",
    ["-q", runtimeZip, "-d", runtimeExtractDir],
    {
      signal: state.controller.signal,
    },
  );

  // Assemble Frontier.mlpackage + design.json + profile.txt for M5 profile
  // (mirrors WhisperNotes' prepare.py `attach()` with zero Python dependency).
  const modelSrc = join(extractDir, "cohere-transcribe-2-nano-coreml", "model");
  const graphM5 = join(runtimeExtractDir, "nano-runtime", "graphs", "M5");
  const frontierDir = join(modelSrc, "Frontier.mlpackage");
  mkdirSync(join(frontierDir, "Data", "com.apple.CoreML", "weights"), {
    recursive: true,
  });
  copyFileSync(
    join(graphM5, "Manifest.json"),
    join(frontierDir, "Manifest.json"),
  );
  copyFileSync(
    join(graphM5, "model.mlmodel"),
    join(frontierDir, "Data", "com.apple.CoreML", "model.mlmodel"),
  );
  copyFileSync(
    join(
      modelSrc,
      "NanoDecoderStep.mlpackage",
      "Data",
      "com.apple.CoreML",
      "weights",
      "weight.bin",
    ),
    join(frontierDir, "Data", "com.apple.CoreML", "weights", "weight.bin"),
  );
  copyFileSync(join(graphM5, "design.json"), join(modelSrc, "design.json"));
  writeFileSync(join(modelSrc, "profile.txt"), "M5\n", "ascii");

  await execFile(binPath, ["--compile-whispernotes", modelSrc, compiledDir], {
    signal: state.controller.signal,
    timeout: 180_000,
  });

  writeFileSync(
    join(compiledDir, READY_MARKER),
    JSON.stringify({
      id: def.id,
      backend: def.backend,
      sha256: actualHash,
      compiledAt: new Date().toISOString(),
    }),
  );

  rmSync(finalDir, { recursive: true, force: true });
  renameSync(compiledDir, finalDir);
}

interface HfSibling {
  rfilename: string;
  size?: number;
}

async function downloadFluidAudioModel(
  def: CoreMlAsrModelDef,
  tmpDir: string,
  finalDir: string,
  state: ActiveDownload,
): Promise<void> {
  const apiUrl = `https://huggingface.co/api/models/${def.hfId}?blobs=true`;
  const res = await fetch(apiUrl, { signal: state.controller.signal });
  if (!res.ok) {
    throw new Error(`Failed to list files for ${def.hfId}: HTTP ${res.status}`);
  }
  const meta = (await res.json()) as { siblings?: HfSibling[] };
  const siblings = meta.siblings ?? [];

  const wanted = siblings.filter((s) => {
    const name = s.rfilename;
    if (def.hfIncludeFiles || def.hfIncludePrefixes) {
      if (def.hfIncludeFiles?.includes(name)) return true;
      if (def.hfIncludePrefixes?.some((p) => name.startsWith(p))) return true;
      return false;
    }
    // Default for Parakeet FluidInference repo: all `.mlmodelc/` files + top-level json/txt.
    if (name.includes(".mlmodelc/")) return true;
    if (
      !name.includes("/") &&
      (name.endsWith(".json") || name.endsWith(".txt"))
    ) {
      return true;
    }
    return false;
  });

  if (wanted.length === 0) {
    throw new Error(`No Core ML model files found in ${def.hfId}`);
  }

  const totalBytes = wanted.reduce((sum, s) => sum + (s.size ?? 0), 0);
  if (totalBytes > 0) {
    state.bytesTotal = totalBytes;
  }

  const outDir = join(tmpDir, "model");
  mkdirSync(outDir, { recursive: true });

  const stripPrefix = def.hfSubfolder ? `${def.hfSubfolder}/` : "";
  const updateProgress = (delta: number) => {
    state.bytesDownloaded += delta;
    const now = Date.now();
    const dt = (now - state.lastUpdate) / 1000;
    if (dt >= 0.4) {
      state.speedBps = Math.round(
        (state.bytesDownloaded - state.lastBytes) / dt,
      );
      state.lastUpdate = now;
      state.lastBytes = state.bytesDownloaded;
    }
  };

  for (const item of wanted) {
    const rel =
      stripPrefix && item.rfilename.startsWith(stripPrefix)
        ? item.rfilename.slice(stripPrefix.length)
        : item.rfilename;
    const dest = join(outDir, rel);
    const url = `https://huggingface.co/${def.hfId}/resolve/main/${item.rfilename}`;
    await streamDownloadFile(url, dest, item.size ?? 0, state, updateProgress);
  }

  writeFileSync(
    join(outDir, READY_MARKER),
    JSON.stringify({
      id: def.id,
      backend: def.backend,
      files: wanted.length,
      downloadedAt: new Date().toISOString(),
    }),
  );

  rmSync(finalDir, { recursive: true, force: true });
  renameSync(outDir, finalDir);
}

export async function downloadCoreMlModel(modelId: string): Promise<void> {
  const def = COREML_ASR_MODELS.find((m) => m.id === modelId);
  if (!def) {
    throw new Error(`Unknown Core ML ASR model: ${modelId}`);
  }
  if (isCoreMlModelDownloaded(def)) return;
  const existing = activeDownloads.get(modelId);
  if (existing && existing.status !== "error") return;

  const cacheDir = getCoreMlCacheDir();
  mkdirSync(cacheDir, { recursive: true });
  // WhisperNotes needs space for zip + extracted + compiled (~2.5x).
  const neededBytes =
    (def.backend === "whispernotes" ? def.sizeBytes * 3 : def.sizeBytes) +
    DOWNLOAD_FREE_BUFFER_BYTES;
  await assertEnoughDiskSpace(cacheDir, neededBytes);

  const state: ActiveDownload = {
    controller: new AbortController(),
    status: "downloading",
    phase: "downloading_model",
    bytesDownloaded: 0,
    bytesTotal: def.sizeBytes,
    speedBps: 0,
    lastUpdate: Date.now(),
    lastBytes: 0,
  };
  activeDownloads.set(modelId, state);

  const finalDir = getCoreMlModelDir(modelId);
  const tmpDir = `${finalDir}.tmp`;
  rmSync(tmpDir, { recursive: true, force: true });
  mkdirSync(tmpDir, { recursive: true });

  try {
    if (def.backend === "whispernotes") {
      await downloadWhisperNotesNano(def, tmpDir, finalDir, state);
    } else {
      await downloadFluidAudioModel(def, tmpDir, finalDir, state);
    }
    rmSync(tmpDir, { recursive: true, force: true });
    activeDownloads.delete(modelId);
    log.info(`Core ML model ${modelId} ready at ${finalDir}`);
  } catch (err) {
    rmSync(tmpDir, { recursive: true, force: true });
    if (state.controller.signal.aborted) {
      activeDownloads.delete(modelId);
      return;
    }
    const msg = describeDownloadError(err);
    state.status = "error";
    state.error = msg;
    state.errorSourceUrl = downloadErrorSourceUrl(err);
    log.error(
      `Failed to download Core ML model ${modelId}: ${errorMessage(err)}`,
    );
  }
}
