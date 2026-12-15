import { zValidator } from "@hono/zod-validator";
import { serverStartSchema } from "@openstyle/validations";
import { Hono } from "hono";
import { describeCoreMlSetupBlocker } from "../lib/coreml-asr/binary.js";
import {
  COREML_ASR_MODELS,
  COREML_ASR_PROVIDER_ID,
  COREML_ASR_PROVIDER_NAME,
  COREML_UNSUPPORTED_PLATFORM_REASON,
  isCoreMlAsrPlatformSupported,
} from "../lib/coreml-asr/constants.js";
import {
  cancelCoreMlDownload,
  clearCoreMlDownloadError,
  coremlDeleteBlocker,
  deleteCoreMlModel,
  downloadCoreMlModel,
  getAllCoreMlModelStatuses,
  getCoreMlModelStatus,
} from "../lib/coreml-asr/models.js";
import {
  canRunCoreMlAsr,
  getCoreMlAsrKeepAliveMinutes,
  startCoreMlInBackground,
  stopCoreMlServer,
} from "../lib/coreml-asr/server.js";
import { deleteBlockedResponse } from "../lib/local-model-delete.js";
import { getDefaultModels } from "../lib/providers.js";
import { stripProviderPrefix } from "../lib/streaming/types.js";

const coremlAsr = new Hono()
  .get("/status", (c) => {
    const platformSupported = isCoreMlAsrPlatformSupported();
    const blockedReason = describeCoreMlSetupBlocker();

    return c.json({
      platformSupported,
      canRun: canRunCoreMlAsr(),
      blockedReason,
      keepAliveMinutes: getCoreMlAsrKeepAliveMinutes(),
      models: platformSupported ? getAllCoreMlModelStatuses() : [],
      modelDefinitions: platformSupported
        ? COREML_ASR_MODELS.map((m) => ({
            id: m.id,
            hfId: m.hfId,
            backend: m.backend,
            family: m.family,
            displayName: m.displayName,
            sizeBytes: m.sizeBytes,
            ramRequired: m.ramRequired,
            speed: m.speed,
            quality: m.quality,
            quantized: m.quantized,
            nativeWordTimestamps: m.nativeWordTimestamps,
            supportsAutoLanguage: m.supportsAutoLanguage,
            supportsCustomVocab: m.supportsCustomVocab,
            ...(m.languages ? { languages: [...m.languages] } : {}),
          }))
        : [],
      setupHint: platformSupported
        ? (blockedReason ??
          `Press Download on a ${COREML_ASR_PROVIDER_NAME} model to fetch weights.`)
        : COREML_UNSUPPORTED_PLATFORM_REASON,
    });
  })
  .post("/models/:model/download", (c) => {
    const modelId = c.req.param("model");
    const status = getCoreMlModelStatus(modelId);
    if (!status) {
      return c.json({ error: `Unknown Core ML ASR model: ${modelId}` }, 400);
    }
    if (status.status === "ready") {
      return c.json({ ok: true, message: "Model already downloaded" });
    }
    if (status.status === "downloading" || status.status === "verifying") {
      return c.json({ ok: true, message: "Download already in progress" });
    }
    if (!canRunCoreMlAsr()) {
      return c.json(
        {
          error: describeCoreMlSetupBlocker() ?? "Core ML ASR is not available",
        },
        400,
      );
    }

    clearCoreMlDownloadError(modelId);
    downloadCoreMlModel(modelId).catch(() => {});
    return c.json({ ok: true, message: "Download started" });
  })
  .post("/models/:model/cancel", (c) => {
    const modelId = c.req.param("model");
    return c.json({ ok: cancelCoreMlDownload(modelId) });
  })
  .delete("/models/:model", (c) => {
    const modelId = c.req.param("model");
    const blocker = coremlDeleteBlocker(modelId);
    if (blocker) return deleteBlockedResponse(c, blocker);
    return c.json({ ok: deleteCoreMlModel(modelId) });
  })
  .post("/server/start", zValidator("json", serverStartSchema), async (c) => {
    let modelId = c.req.valid("json").modelId;
    if (!modelId) {
      const defaults = getDefaultModels();
      if (defaults.voice?.provider === COREML_ASR_PROVIDER_ID) {
        modelId = stripProviderPrefix(defaults.voice.model_id);
      }
    }
    if (!modelId) {
      return c.json({ error: "No Core ML ASR model specified" }, 400);
    }
    if (getCoreMlModelStatus(modelId)?.status !== "ready") {
      return c.json({ error: `Model ${modelId} is not downloaded` }, 400);
    }
    startCoreMlInBackground(modelId);
    return c.json({ ok: true });
  })
  .post("/server/stop", async (c) => {
    await stopCoreMlServer();
    return c.json({ ok: true });
  });

export default coremlAsr;
