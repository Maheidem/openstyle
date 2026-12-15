import { type ChildProcess, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdir, unlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createAppLogger, errorMessage } from "@openstyle/utils";
import {
  type AsrTranscriptMode,
  clampMlxKeepAliveMinutes,
  MLX_KEEP_ALIVE_ALWAYS,
  MLX_KEEP_ALIVE_DEFAULT_MINUTES,
} from "@openstyle/validations";
import { readSetting } from "../db.js";
import { canRunCoreMlAsr, getCoreMlAsrBinaryPath } from "./binary.js";
import { getCoreMlAsrModel, getCoreMlModelDir } from "./constants.js";

const log = createAppLogger("coreml-asr");
const START_TIMEOUT_MS = 120_000;
const TRANSCRIBE_TIMEOUT_MS = 300_000;

export interface CoreMlAlignedWord {
  text: string;
  start: number;
  end: number;
}

export interface CoreMlTranscript {
  text: string;
  language?: string;
  words?: CoreMlAlignedWord[];
}

interface WorkerResponse {
  id?: number;
  type?: string;
  model?: string;
  text?: string;
  language?: string;
  words?: CoreMlAlignedWord[];
  items?: Array<{
    text: string;
    language?: string;
    words?: CoreMlAlignedWord[];
  }>;
  error?: string;
  loadMs?: number;
  elapsedMs?: number;
}

interface PendingRequest {
  resolve: (value: WorkerResponse) => void;
  reject: (err: Error) => void;
  timeout: ReturnType<typeof setTimeout>;
}

let workerProcess: ChildProcess | null = null;
let workerStarted = false;
let currentModelId: string | null = null;
let currentMode: string | null = null;
let startPromise: Promise<void> | null = null;
let stdoutBuffer = "";
let nextRequestId = 1;
let unloadTimer: ReturnType<typeof setTimeout> | null = null;
let lifecyclePromise: Promise<void> = Promise.resolve();
const pending = new Map<number, PendingRequest>();

let startupResolve: (() => void) | null = null;
let startupReject: ((err: Error) => void) | null = null;

function stopWorkerOnExit(): void {
  const proc = workerProcess;
  if (!proc) return;
  try {
    proc.stdin?.write(`${JSON.stringify({ type: "shutdown" })}\n`);
  } catch {
    // best effort during process teardown
  }
  try {
    proc.kill("SIGTERM");
  } catch {
    // best effort during process teardown
  }
}

process.once("exit", stopWorkerOnExit);

export { canRunCoreMlAsr };

export function isCoreMlServerRunning(): boolean {
  return workerProcess !== null && workerStarted && currentModelId !== null;
}

export function getCoreMlAsrWorkerState(): {
  model: string | null;
  state: "stopped" | "starting" | "ready";
} {
  if (workerProcess && workerStarted && currentModelId) {
    return { model: currentModelId, state: "ready" };
  }
  if (startPromise) {
    return { model: currentModelId, state: "starting" };
  }
  return { model: null, state: "stopped" };
}

export function getCoreMlAsrKeepAliveMinutes(): number {
  try {
    const value = readSetting("mlx_asr_keep_alive_minutes");
    if (value === undefined) return MLX_KEEP_ALIVE_DEFAULT_MINUTES;
    return clampMlxKeepAliveMinutes(Number(value));
  } catch {
    return MLX_KEEP_ALIVE_DEFAULT_MINUTES;
  }
}

function clearUnloadTimer(): void {
  if (unloadTimer) {
    clearTimeout(unloadTimer);
    unloadTimer = null;
  }
}

function scheduleUnload(): void {
  clearUnloadTimer();
  const minutes = getCoreMlAsrKeepAliveMinutes();
  if (minutes === MLX_KEEP_ALIVE_ALWAYS) return;
  const delayMs = minutes * 60_000;
  unloadTimer = setTimeout(() => {
    unloadTimer = null;
    if (pending.size > 0 || startPromise) return;
    log.info(`Idle for ${minutes}m; stopping coreml-asr worker`);
    void stopCoreMlServer();
  }, delayMs);
  unloadTimer.unref?.();
}

export function applyCoreMlAsrRetentionPolicy(): void {
  if (!workerProcess) return;
  if (pending.size > 0 || startPromise) return;
  scheduleUnload();
}

function failAllPending(err: Error): void {
  if (startupReject) {
    const reject = startupReject;
    startupResolve = null;
    startupReject = null;
    reject(err);
  }
  for (const [id, req] of pending) {
    clearTimeout(req.timeout);
    pending.delete(id);
    req.reject(err);
  }
}

function handleStdoutLine(line: string): void {
  if (!line.trim()) return;
  let msg: WorkerResponse;
  try {
    msg = JSON.parse(line) as WorkerResponse;
  } catch {
    log.warn(`Ignoring non-JSON line from coreml-asr: ${line.slice(0, 120)}`);
    return;
  }

  if (msg.type === "started") {
    workerStarted = true;
    if (startupResolve) {
      const resolve = startupResolve;
      startupResolve = null;
      startupReject = null;
      resolve();
    }
    return;
  }

  if (typeof msg.id === "number") {
    const req = pending.get(msg.id);
    if (!req) return;
    pending.delete(msg.id);
    clearTimeout(req.timeout);
    if (msg.type === "error") {
      req.reject(new Error(msg.error ?? "Core ML worker error"));
    } else {
      req.resolve(msg);
    }
  }
}

function spawnWorkerProcess(): Promise<void> {
  const binPath = getCoreMlAsrBinaryPath();
  if (!binPath) {
    return Promise.reject(
      new Error("Core ML speech worker binary (coreml-asr) not found."),
    );
  }

  return new Promise<void>((resolve, reject) => {
    stdoutBuffer = "";
    workerStarted = false;

    const proc = spawn(binPath, [], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    workerProcess = proc;

    const timer = setTimeout(() => {
      if (!workerStarted) {
        try {
          proc.kill("SIGKILL");
        } catch {
          // ignore
        }
        failAllPending(new Error("Timed out starting coreml-asr worker"));
      }
    }, START_TIMEOUT_MS);

    startupResolve = () => {
      clearTimeout(timer);
      resolve();
    };
    startupReject = (err: Error) => {
      clearTimeout(timer);
      reject(err);
    };

    proc.stdout?.on("data", (chunk: Buffer) => {
      stdoutBuffer += chunk.toString("utf8");
      let idx = stdoutBuffer.indexOf("\n");
      while (idx >= 0) {
        const line = stdoutBuffer.slice(0, idx);
        stdoutBuffer = stdoutBuffer.slice(idx + 1);
        handleStdoutLine(line);
        idx = stdoutBuffer.indexOf("\n");
      }
    });

    proc.stderr?.on("data", (chunk: Buffer) => {
      const text = chunk.toString("utf8").trim();
      if (text) log.debug(`[worker] ${text}`);
    });

    proc.on("error", (err: Error) => {
      clearTimeout(timer);
      if (workerProcess === proc) {
        workerProcess = null;
        workerStarted = false;
        currentModelId = null;
        currentMode = null;
      }
      failAllPending(err);
    });

    proc.on("exit", (code, signal) => {
      clearTimeout(timer);
      if (workerProcess === proc) {
        workerProcess = null;
        workerStarted = false;
        currentModelId = null;
        currentMode = null;
      }
      failAllPending(
        new Error(
          `coreml-asr exited unexpectedly (code=${code ?? "null"}, signal=${signal ?? "null"})`,
        ),
      );
    });
  });
}

function sendRequest(
  payload: Record<string, unknown>,
  timeoutMs = TRANSCRIBE_TIMEOUT_MS,
): Promise<WorkerResponse> {
  const proc = workerProcess;
  if (!proc?.stdin || !workerStarted) {
    return Promise.reject(new Error("coreml-asr worker is not running"));
  }
  const id = nextRequestId++;
  return new Promise<WorkerResponse>((resolve, reject) => {
    const timeout = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`coreml-asr request timed out after ${timeoutMs}ms`));
    }, timeoutMs);

    pending.set(id, { resolve, reject, timeout });
    try {
      proc.stdin!.write(`${JSON.stringify({ id, ...payload })}\n`);
    } catch (err) {
      pending.delete(id);
      clearTimeout(timeout);
      reject(err instanceof Error ? err : new Error(errorMessage(err)));
    }
  });
}

export function ensureCoreMlServerRunning(
  modelId: string,
  opts?: { mode?: "single" | "batch" | "original"; language?: string },
): Promise<void> {
  const run = lifecyclePromise.then(() =>
    ensureCoreMlServerRunningLocked(modelId, opts),
  );
  lifecyclePromise = run.catch(() => undefined);
  return run;
}

async function ensureCoreMlServerRunningLocked(
  modelId: string,
  opts?: { mode?: "single" | "batch" | "original"; language?: string },
): Promise<void> {
  clearUnloadTimer();
  const def = getCoreMlAsrModel(modelId);
  if (!def) {
    throw new Error(`Unknown Core ML ASR model: ${modelId}`);
  }
  const desiredMode =
    def.backend === "whispernotes" ? (opts?.mode ?? "single") : "default";

  if (
    workerProcess &&
    workerStarted &&
    currentModelId === modelId &&
    currentMode === desiredMode
  ) {
    return;
  }

  const promise = (async () => {
    if (!workerProcess || !workerStarted) {
      await spawnWorkerProcess();
    }
    const modelDir = getCoreMlModelDir(modelId);
    const res = await sendRequest(
      {
        type: "load",
        backend: def.backend,
        modelId: def.id,
        modelDir,
        ...(def.backend === "whispernotes" ? { mode: desiredMode } : {}),
        ...(opts?.language ? { language: opts.language } : {}),
      },
      START_TIMEOUT_MS,
    );
    currentModelId = modelId;
    currentMode = desiredMode;
    log.info(
      `Loaded Core ML model ${modelId} (${def.backend}/${desiredMode}) in ${res.loadMs ?? 0}ms`,
    );
  })();

  startPromise = promise;
  try {
    await promise;
  } finally {
    if (startPromise === promise) {
      startPromise = null;
    }
  }
}

export function startCoreMlInBackground(modelId: string): void {
  if (getCoreMlAsrKeepAliveMinutes() === 0) return;
  if (workerProcess && workerStarted && currentModelId === modelId) return;
  if (startPromise && currentModelId === modelId) return;

  ensureCoreMlServerRunning(modelId)
    .then(() => {
      log.info(`Pre-warmed Core ML model ${modelId}`);
    })
    .catch((err: Error) => {
      log.warn(`Core ML pre-warm failed for ${modelId}: ${err.message}`);
    });
}

export async function transcribeWithCoreMlAsr(opts: {
  modelId: string;
  audio: Uint8Array;
  pcmSampleRate?: number;
  language?: string;
  wordTimestamps?: boolean;
  transcriptMode?: AsrTranscriptMode;
  vocab?: string[];
  mode?: "single" | "batch" | "original";
  deferUnload?: boolean;
}): Promise<CoreMlTranscript> {
  await ensureCoreMlServerRunning(opts.modelId, {
    mode: opts.mode,
    language: opts.language,
  });

  const isPcm = opts.pcmSampleRate !== undefined;
  const dir = join(tmpdir(), "openstyle-coreml-asr");
  await mkdir(dir, { recursive: true });
  const audioPath = join(dir, `${randomUUID()}.${isPcm ? "pcm" : "wav"}`);
  await writeFile(audioPath, opts.audio);

  try {
    const res = await sendRequest({
      type: "transcribe",
      audioPath,
      ...(isPcm ? { pcmSampleRate: opts.pcmSampleRate } : {}),
      ...(opts.language ? { language: opts.language } : {}),
      ...(opts.wordTimestamps ? { wordTimestamps: true } : {}),
      ...(opts.transcriptMode ? { transcriptMode: opts.transcriptMode } : {}),
      ...(opts.vocab?.length ? { vocab: opts.vocab } : {}),
    });

    return {
      text: res.text ?? "",
      ...(res.language ? { language: res.language } : {}),
      ...(res.words?.length ? { words: res.words } : {}),
    };
  } finally {
    unlink(audioPath).catch(() => {});
    if (!opts.deferUnload) {
      applyCoreMlAsrRetentionPolicy();
    }
  }
}

export async function stopCoreMlServer(): Promise<void> {
  clearUnloadTimer();
  const proc = workerProcess;
  workerProcess = null;
  workerStarted = false;
  currentModelId = null;
  currentMode = null;

  if (!proc) return;

  await new Promise<void>((resolve) => {
    const forceTimer = setTimeout(() => {
      try {
        proc.kill("SIGKILL");
      } catch {
        // ignore
      }
      resolve();
    }, 3000);

    proc.once("exit", () => {
      clearTimeout(forceTimer);
      resolve();
    });

    try {
      proc.stdin?.write(`${JSON.stringify({ type: "shutdown" })}\n`);
      proc.stdin?.end();
    } catch {
      try {
        proc.kill("SIGTERM");
      } catch {
        clearTimeout(forceTimer);
        resolve();
      }
    }
  });
}
