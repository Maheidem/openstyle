import { upgradeWebSocket } from "@hono/node-server";
import { createAppLogger, errorMessage } from "@openstyle/utils";
import {
  type AsrTranscriptMode,
  parseAsrTranscriptMode,
  SETTINGS_KEYS,
  type StreamClientMessage,
  type StreamServerMessage,
} from "@openstyle/validations";
import { Hono } from "hono";
import { getApiKey } from "../lib/api-keys.js";
import { readSetting } from "../lib/db.js";
import { beginDictation, endDictation } from "../lib/dictation-activity.js";
import { saveProcessedHistory, saveRawHistory } from "../lib/history-store.js";
import {
  getLanguagesSetting,
  getTranslateModeSetting,
  pinnedLanguage,
  resolveLanguageOverride,
} from "../lib/language.js";
import {
  postProcess,
  prewarmPostProcess,
  resolveAppContextForCleanup,
} from "../lib/post-process.js";
import { getDefaultModels } from "../lib/providers.js";
import { voiceProviderCategory } from "../lib/streaming/local-providers.js";
import {
  openStreamingSession,
  supportsSessionTransport,
  supportsStreaming,
} from "../lib/streaming/registry.js";
import { shouldKeepStreamingUpstreamAlive } from "../lib/streaming/session-policy.js";
import {
  type StreamSession,
  stripProviderPrefix,
} from "../lib/streaming/types.js";
import { cleanAsrText } from "../lib/transcription-pipeline.js";
import { resolveAsrVocabularyBias } from "../lib/vocabulary-bias.js";

const log = createAppLogger("stream");
const LOG_STREAM_PARTIALS =
  (process.env.OPENSTYLE_LOG_STREAM_PARTIALS ??
    process.env.FREESTYLE_LOG_STREAM_PARTIALS) === "1";
const LOG_PIPELINE_LATENCY =
  (process.env.OPENSTYLE_LOG_PIPELINE_LATENCY ??
    process.env.FREESTYLE_LOG_PIPELINE_LATENCY) !== "0";

type Socket = { send: (data: string) => void; close: () => void };

function sendJson(ws: Pick<Socket, "send">, msg: StreamServerMessage): void {
  ws.send(JSON.stringify(msg));
}

const stream = new Hono().get(
  "/",
  upgradeWebSocket(() => {
    let upstream: StreamSession | null = null;
    let closed = false;
    let sessionTransportUnavailable = false;
    let sessionStartTime = Date.now();
    /** Set when the client sends `commit` — measures Soniox finalize tail only. */
    let commitTime = 0;
    let voiceDefaults: { provider: string; model_id: string } | null = null;
    /** Fingerprint of the settings the current upstream session was built with. */
    let upstreamConfigKey: string | null = null;
    let appContext: string | null = null;
    // Per-recording language pin from a language hotkey (the "start" message's
    // `language` field), raw (`resolveLanguageOverride` normalizes it). Reset to null only
    // by a fresh "start" — a mid-recording reconnect (onClose → connectUpstream)
    // does not send a new "start", so the pin survives that reconnect, which is
    // correct: nothing should change the pinned language mid-recording.
    let languageOverride: string | null = null;
    const effectiveAppContext = (): string | null =>
      resolveAppContextForCleanup(appContext);
    let audioDurationMs = 0;
    /** Audio received while the upstream socket is still connecting. */
    let pendingAudioChunks: ArrayBuffer[] = [];
    let pendingChunksDropped = false;
    let pendingCommit = false;
    let reconnectAttempts = 0;
    let readyToken = 0;
    let notifiedReadyToken = 0;
    const MAX_RECONNECT_ATTEMPTS = 3;
    const MAX_PENDING_AUDIO_CHUNKS = 500;
    type ResolvedStreamConfig = NonNullable<
      ReturnType<typeof resolveStreamConfig>
    >;
    type AnnouncedStreamConfig = {
      config: ResolvedStreamConfig;
      canStream: boolean;
      canUseSessionTransport: boolean;
      modelShort: string;
    };

    /** Resolve the settings a session transport depends on, plus a compare key. */
    function resolveStreamConfig(): {
      voice: { provider: string; model_id: string };
      languages: string[];
      /** The hotkey pin, when one was really used (issue #443). */
      pin: string | null;
      translate: boolean;
      bias: ReturnType<typeof resolveAsrVocabularyBias>;
      transcriptMode: AsrTranscriptMode;
      key: string;
    } | null {
      const voice = getDefaultModels().voice;
      if (!voice) return null;
      const storedLanguages = getLanguagesSetting();
      const languages = resolveLanguageOverride(
        languageOverride,
        storedLanguages,
      );
      const translate = getTranslateModeSetting(storedLanguages);
      const bias = resolveAsrVocabularyBias(
        voice.provider,
        voice.model_id,
        true,
      );
      const transcriptMode = parseAsrTranscriptMode(
        readSetting(SETTINGS_KEYS.asrTranscriptMode),
      );
      return {
        voice,
        languages,
        pin: pinnedLanguage(languageOverride, storedLanguages),
        translate,
        bias,
        transcriptMode,
        key: JSON.stringify([
          voice.provider,
          voice.model_id,
          languages,
          translate,
          bias,
          transcriptMode,
        ]),
      };
    }

    function flushPendingAudio(): void {
      if (!upstream) return;
      for (const chunk of pendingAudioChunks) {
        upstream.sendAudio(chunk);
      }
      pendingAudioChunks = [];
    }

    function closeUpstreamSession(
      session: StreamSession | null | undefined,
    ): void {
      if (!session) return;
      if (upstream === session) {
        upstream = null;
        upstreamConfigKey = null;
      }
      try {
        session.close();
      } catch {}
    }

    function notifySessionReady(
      ws: Pick<Socket, "send">,
      model: string,
      token: number,
    ): void {
      if (token !== readyToken || notifiedReadyToken === token) return;
      notifiedReadyToken = token;
      flushPendingAudio();
      if (voiceDefaults?.provider === "soniox") {
        prewarmPostProcess();
      }
      sendJson(ws, { type: "session.ready", model });
      if (pendingCommit) {
        pendingCommit = false;
        upstream?.commit();
      }
    }

    /** Providers without a session transport are ready as soon as they are announced. */
    function sendReadyWithoutTransport(
      ws: Pick<Socket, "send">,
      model: string,
    ): void {
      readyToken++;
      notifiedReadyToken = readyToken;
      sendJson(ws, { type: "session.ready", model });
    }

    function afterSessionReady(
      ws: Pick<Socket, "send">,
      session: StreamSession,
      model: string,
      token: number,
    ): void {
      const ready = session.waitUntilReady?.();
      if (!ready) return;
      void ready
        .then(() => {
          if (closed || upstream !== session) return;
          notifySessionReady(ws, model, token);
        })
        .catch((err: Error) => {
          if (closed) return;
          sendJson(ws, {
            type: "error",
            message: err.message,
          });
        });
    }

    function announceConfig(ws: Socket): AnnouncedStreamConfig | null {
      const config = resolveStreamConfig();
      if (!config) {
        sendJson(ws, {
          type: "error",
          message: "No voice model configured",
        });
        ws.close();
        return null;
      }
      const voice = config.voice;
      voiceDefaults = voice;

      const canStream = supportsStreaming(voice.provider, voice.model_id);
      const canUseSessionTransport = supportsSessionTransport(
        voice.provider,
        voice.model_id,
      );

      const modelShort = stripProviderPrefix(voice.model_id);

      sendJson(ws, {
        type: "config",
        model: modelShort,
        streaming: canStream,
        sessionTransport: canUseSessionTransport,
        providerCategory: voiceProviderCategory(voice.provider),
      });

      return {
        config,
        canStream,
        canUseSessionTransport,
        modelShort,
      };
    }

    /** Tell the client that connecting upstream failed. Never throws. */
    function reportConnectError(ws: Pick<Socket, "send">, err: unknown): void {
      if (closed) return;
      const message = errorMessage(err);
      try {
        sendJson(ws, { type: "error", message });
      } catch {}
    }

    function connectUpstream(
      ws: Socket,
      announced?: AnnouncedStreamConfig,
    ): void {
      const resolved = announced ?? announceConfig(ws);
      if (!resolved) return;

      const { config, canStream, canUseSessionTransport, modelShort } =
        resolved;
      const voice = config.voice;

      const apiKey = getApiKey(voice.provider);
      if (!apiKey) {
        sendJson(ws, {
          type: "error",
          message: `No API key for ${voice.provider}`,
        });
        ws.close();
        return;
      }

      if (!canUseSessionTransport) {
        sendReadyWithoutTransport(ws, modelShort);
        return;
      }

      upstreamConfigKey = config.key;

      const token = ++readyToken;
      // A transport can call a callback inside openStreamingSession, before
      // `session` has a value. A `const` would throw there. Keep the error and
      // report it after the assignment.
      let session: StreamSession | undefined;
      let earlyError: { message: string; code?: string } | undefined;
      const failUpstream = (
        failed: StreamSession,
        message: string,
        code?: string,
      ): void => {
        sessionTransportUnavailable = true;
        sendJson(ws, {
          type: "config",
          streaming: false,
          sessionTransport: false,
          model: modelShort,
        });
        sendJson(ws, {
          type: "error",
          ...(code ? { code } : {}),
          message,
        });
        closeUpstreamSession(failed);
      };
      session = openStreamingSession({
        providerId: voice.provider,
        apiKey,
        model: voice.model_id,
        languages: config.languages,
        translate: config.translate,
        bias: config.bias,
        transcriptMode: config.transcriptMode,
        appContext: effectiveAppContext(),
        callbacks: {
          onReady: (readyModel) => {
            if (upstream !== session) return;
            reconnectAttempts = 0;
            notifySessionReady(ws, readyModel || modelShort, token);
          },
          onPartial: (text) => {
            if (upstream !== session) return;
            if (LOG_STREAM_PARTIALS) {
              log.info(`partial ${voice.provider}/${modelShort}: ${text}`);
            }
            sendJson(ws, { type: "partial", text });
          },
          onFinal: async (rawText, detectedLanguage) => {
            if (upstream !== session) return;
            // Only a detection counts: with a language sent, it is not one.
            const languageHint = {
              pin: config.pin,
              asr:
                config.languages.length === 0
                  ? (detectedLanguage ?? null)
                  : null,
            };
            // Dictation-activity lease for the streaming path (Defect C,
            // specs/meeting-llm-queue.md §2.6). `beginDictation()` had exactly two
            // callers in the repo before this (`routes/transcribe.ts`,
            // `routes/transcribe-file.ts`), so a live dictation on this socket —
            // including MLX ASR, which is served over exactly this path
            // (`streaming/providers/mlx-local.ts`) — was invisible to the repo's
            // only cross-feature arbitration primitive: the meeting transcriber's
            // whisper-local yield and `diarize.ts`'s ANE yield both read "idle"
            // while the user was still dictating.

            // Scoped to finalize + cleanup, never to the connection (spec §6
            // constraint 6): the WS session lives for the whole recording, and
            // `waitForDictationIdle` refreshes `lastActiveAt` on every poll that
            // sees activity — a session-length lease would starve meeting
            // transcription and diarization for that entire window. The lease is
            // handed to the cleanup promise chain below (the long pole); every
            // other exit — the empty-transcript early return, a synchronous throw,
            // the stale-session return above — releases it in the finally.
            beginDictation();
            let leaseHandedToCleanup = false;
            try {
              // Same sanitize and vocabulary-prompt-echo guard as the REST
              // /api/transcribe path. Compare against the terms actually sent
              // for *this* session's bias.
              rawText = cleanAsrText(rawText, config.bias);

              // Use commitTime (when the user stopped speaking) to measure only
              // finalization + cleanup latency, not the entire recording session.
              const durationMs =
                commitTime > 0
                  ? Date.now() - commitTime
                  : Date.now() - sessionStartTime;
              if (!shouldKeepStreamingUpstreamAlive(voice.provider)) {
                closeUpstreamSession(session);
              }

              if (!rawText?.trim()) {
                sendJson(ws, { type: "final", text: "" });
                return;
              }

              const useFastHandoff =
                canStream && voiceDefaults!.provider === "soniox";
              const sttAfterCommitMs =
                commitTime > 0 ? Date.now() - commitTime : durationMs;

              const cleanup = postProcess(rawText, effectiveAppContext(), {
                languages: config.languages,
                source: useFastHandoff
                  ? "streaming_handoff"
                  : canStream
                    ? "streaming"
                    : "batch",
                ...(useFastHandoff ? { includeTimings: true } : {}),
              });

              cleanup
                .then((pp) => {
                  // STT and post-processing run on separate models here, so the
                  // user-perceived latency is commit → cleaned text, not just the
                  // raw transcript. Measure after cleanup resolves. (The Openstyle
                  // Cloud streaming path above already includes cleanup because
                  // the DO returns cleaned text in a single response.)
                  const totalDurationMs =
                    commitTime > 0 ? Date.now() - commitTime : durationMs;
                  if (LOG_PIPELINE_LATENCY) {
                    const handoffTimings = pp.timings;
                    if (handoffTimings) {
                      const { handoffMs, llmMs } = handoffTimings;
                      const e2eMs = sttAfterCommitMs + handoffMs + llmMs;
                      log.info(
                        `[pipeline] stt=${sttAfterCommitMs}ms handoff=${handoffMs}ms llm=${llmMs}ms e2e=${e2eMs}ms | ${voiceDefaults!.provider}/${voiceDefaults!.model_id} → ${pp.llmModel ?? "—"}`,
                      );
                    } else {
                      log.info(
                        `[pipeline] session=${totalDurationMs}ms stt_after_commit=${sttAfterCommitMs}ms | ${voiceDefaults!.provider}/${voiceDefaults!.model_id}`,
                      );
                    }
                  }
                  if (!closed) {
                    sendJson(ws, { type: "final", text: pp.cleaned });
                  }
                  try {
                    saveProcessedHistory({
                      rawText,
                      cleanedText: pp.cleaned !== rawText ? pp.cleaned : null,
                      voiceProvider: voiceDefaults!.provider,
                      voiceModel: voiceDefaults!.model_id,
                      llmProvider: pp.llmProvider,
                      llmModel: pp.llmModel,
                      durationMs: totalDurationMs,
                      audioDurationMs,
                      inputTokens: pp.inputTokens,
                      outputTokens: pp.outputTokens,
                      costUsd: pp.costUsd,
                      cleanupSkipped: pp.cleanupSkipped ?? null,
                      languageHint,
                    });
                  } catch (err) {
                    log.error(`Failed to save history: ${err}`);
                  }
                })
                .catch(() => {
                  if (!closed) {
                    sendJson(ws, { type: "final", text: rawText });
                  }
                  try {
                    saveRawHistory({
                      rawText,
                      voiceProvider: voiceDefaults!.provider,
                      voiceModel: voiceDefaults!.model_id,
                      durationMs:
                        commitTime > 0 ? Date.now() - commitTime : durationMs,
                      audioDurationMs,
                      languageHint,
                    });
                  } catch {}
                })
                // The cleanup chain owns the lease from here: `.finally` runs whether
                // cleanup resolved, rejected, or its `.catch` itself threw, so the
                // counter falls exactly once per raised session.
                .finally(() => endDictation());
              leaseHandedToCleanup = true;
            } finally {
              if (!leaseHandedToCleanup) endDictation();
            }
          },
          onError: (message, code) => {
            if (!session) {
              earlyError = { message, ...(code ? { code } : {}) };
              return;
            }
            if (upstream !== session) return;
            failUpstream(session, message, code);
          },
          onClose: () => {
            // Ignore close from a superseded socket (replaced on a later "start").
            if (upstream !== session) return;
            upstream = null;
            if (
              !closed &&
              !sessionTransportUnavailable &&
              reconnectAttempts < MAX_RECONNECT_ATTEMPTS
            ) {
              reconnectAttempts++;
              try {
                connectUpstream(ws);
              } catch (err) {
                reportConnectError(ws, err);
              }
            }
          },
        },
      });
      upstream = session;
      if (earlyError) {
        failUpstream(session, earlyError.message, earlyError.code);
        return;
      }
      afterSessionReady(ws, session, modelShort, token);
    }

    /** Run when the client socket closes or fails. */
    function teardown(): void {
      closed = true;
      pendingAudioChunks = [];
      pendingCommit = false;
      closeUpstreamSession(upstream);
    }

    return {
      onOpen(_event, ws) {
        try {
          const announced = announceConfig(ws);
          if (!announced) return;
          if (!announced.canUseSessionTransport) {
            sendReadyWithoutTransport(ws, announced.modelShort);
            return;
          }
          if (
            !shouldKeepStreamingUpstreamAlive(announced.config.voice.provider)
          ) {
            return;
          }
          connectUpstream(ws, announced);
        } catch (err) {
          const message = errorMessage(err);
          sendJson(ws, { type: "error", message });
          ws.close();
        }
      },

      onMessage(event, ws) {
        const data = event.data;
        // Note: Buffer is an ArrayBuffer view, so this covers Node Buffers too.
        if (data instanceof ArrayBuffer || ArrayBuffer.isView(data)) {
          const buf =
            data instanceof ArrayBuffer
              ? data
              : (data.buffer.slice(
                  data.byteOffset,
                  data.byteOffset + data.byteLength,
                ) as ArrayBuffer);
          if (
            !upstream ||
            (!upstream.waitUntilReady && notifiedReadyToken !== readyToken)
          ) {
            if (pendingAudioChunks.length < MAX_PENDING_AUDIO_CHUNKS) {
              pendingAudioChunks.push(buf);
            } else if (!pendingChunksDropped) {
              // Tell the client so it can fall back to the recorded WAV
              // instead of silently losing audio.
              pendingChunksDropped = true;
              sendJson(ws, {
                type: "error",
                message: "Streaming session stalled; audio buffer overflow",
              });
            }
            return;
          }
          upstream.sendAudio(buf);
          return;
        }

        let msg: StreamClientMessage;
        try {
          msg = JSON.parse(
            typeof event.data === "string"
              ? event.data
              : new TextDecoder().decode(event.data as unknown as ArrayBuffer),
          );
        } catch {
          return;
        }

        switch (msg.type) {
          case "context":
            appContext = msg.context ?? null;
            upstream?.setContext?.(effectiveAppContext());
            break;
          case "start": {
            sessionStartTime = Date.now();
            audioDurationMs = 0;
            commitTime = 0;
            appContext = msg.context ?? null;
            languageOverride =
              typeof msg.language === "string" ? msg.language : null;
            pendingAudioChunks = [];
            pendingChunksDropped = false;
            pendingCommit = false;
            reconnectAttempts = 0;
            // A prior upstream error disables session transport only for the
            // rest of that recording; each new recording gets a fresh attempt.
            sessionTransportUnavailable = false;
            // Reuse the session only if the settings it was built with
            // (provider, model, language, vocabulary bias) are unchanged.
            const nextConfig = resolveStreamConfig();
            const sameConfig =
              upstreamConfigKey !== null &&
              nextConfig?.key === upstreamConfigKey;
            const keepWarm =
              nextConfig !== null &&
              shouldKeepStreamingUpstreamAlive(nextConfig.voice.provider);
            if (upstream?.reset && sameConfig && keepWarm) {
              upstream.reset();
              const voice = voiceDefaults ?? getDefaultModels().voice;
              if (voice) {
                const token = ++readyToken;
                if (upstream.waitUntilReady) {
                  afterSessionReady(
                    ws,
                    upstream,
                    stripProviderPrefix(voice.model_id),
                    token,
                  );
                } else {
                  notifySessionReady(
                    ws,
                    stripProviderPrefix(voice.model_id),
                    token,
                  );
                }
              }
              break;
            }
            if (upstream) {
              closeUpstreamSession(upstream);
            }
            try {
              connectUpstream(ws);
            } catch (err) {
              reportConnectError(ws, err);
            }
            break;
          }
          case "commit":
            commitTime = Date.now();
            if (msg.audioDurationMs && msg.audioDurationMs > 0) {
              audioDurationMs = msg.audioDurationMs;
              upstream?.setAudioDurationMs?.(audioDurationMs);
            }
            if (msg.context !== undefined) {
              appContext = msg.context;
              upstream?.setContext?.(effectiveAppContext());
            }
            if (
              upstream &&
              (upstream.waitUntilReady || notifiedReadyToken === readyToken)
            ) {
              upstream.commit();
            } else {
              pendingCommit = true;
            }
            break;
          case "cancel":
            pendingCommit = false;
            pendingAudioChunks = [];
            if (
              upstream &&
              voiceDefaults &&
              !shouldKeepStreamingUpstreamAlive(voiceDefaults.provider)
            ) {
              closeUpstreamSession(upstream);
            } else {
              upstream?.cancel();
            }
            break;
        }
      },

      onClose: teardown,
      onError: teardown,
    };
  }),
);

export default stream;
