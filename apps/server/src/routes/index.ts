import { zValidator } from "@hono/zod-validator";
import { createAppLogger } from "@openstyle/utils";
import { clientErrorSchema } from "@openstyle/validations";
import { Hono } from "hono";
import apiKeys from "./api-keys.js";
import chat from "./chat.js";
import configRoute from "./config.js";
import coremlAsr from "./coreml-asr.js";
import dismissedNotifications from "./dismissed-notifications.js";
import history from "./history.js";
import jobs from "./jobs.js";
import ledger from "./ledger.js";
import meetings from "./meetings.js";
import meetingsChat from "./meetings-chat.js";
import meetingsImport from "./meetings-import.js";
import meetingsRuns from "./meetings-runs.js";
import mlxAsr from "./mlx-asr.js";
import mlxEmbed from "./mlx-embed.js";
import mlxLlm from "./mlx-llm.js";
import models from "./models.js";
import postProcessRoute from "./post-process-route.js";
import search from "./search.js";
import servers from "./servers.js";
import settings from "./settings.js";
import streamRoute from "./stream.js";
import system from "./system.js";
import transcribe, { transcribePreWarmRoute } from "./transcribe.js";
import transcribeFile from "./transcribe-file.js";
import vocabulary from "./vocabulary.js";
import voiceprints from "./voiceprints.js";
import whisper from "./whisper.js";

const clientLog = createAppLogger("renderer");

const apiRouter = new Hono()
  .get("/health", (c) => c.json({ status: "ok", name: "openstyle" }))
  // Crash/error reports from the renderer (window.onerror, unhandled
  // rejections, React error boundary), persisted to the local log file for
  // diagnostics. Only message/stack/source/context are accepted — callers
  // must never include transcript or clipboard text.
  .post("/client-error", zValidator("json", clientErrorSchema), (c) => {
    const { message, stack, source = "renderer" } = c.req.valid("json");
    clientLog.error(`[${source}] ${message}${stack ? `\n${stack}` : ""}`);

    return c.json({ ok: true });
  })
  .route("/settings", settings)
  .route("/config", configRoute)
  .route("/keys", apiKeys)
  .route("/models", models)
  .route("/servers", servers)
  .route("/transcribe", transcribe)
  .route("/transcribe", transcribePreWarmRoute)
  .route("/transcribe", transcribeFile)
  .route("/history", history)
  .route("/jobs", jobs)
  .route("/meetings", meetings)
  .route("/meetings", meetingsImport)
  .route("/meetings", meetingsRuns)
  .route("/meetings", meetingsChat)
  .route("/chat", chat)
  .route("/ledger", ledger)
  .route("/search", search)
  .route("/dismissed-notifications", dismissedNotifications)
  .route("/vocabulary", vocabulary)
  .route("/voiceprints", voiceprints)
  .route("/post-process", postProcessRoute)
  .route("/whisper", whisper)
  .route("/mlx-asr", mlxAsr)
  .route("/coreml-asr", coremlAsr)
  .route("/mlx-llm", mlxLlm)
  .route("/mlx-embed", mlxEmbed)
  .route("/system", system);

const router = new Hono()
  .route("/api", apiRouter)
  .route("/stream", streamRoute);

export default router;
