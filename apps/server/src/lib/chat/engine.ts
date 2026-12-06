import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { createAppLogger, errorMessage } from "@openstyle/utils";
import type {
  ChatActionProposalBlock,
  ChatBlock,
  ChatCite,
  ChatMessage,
  ChatScope,
  ChatStreamEvent,
  ChatTraceStep,
} from "@openstyle/validations";
import { parseServerModelId } from "@openstyle/validations";
import {
  generateText,
  type LanguageModel,
  type ModelMessage,
  stepCountIs,
  streamText,
} from "ai";
import { getApiKey } from "../api-keys.js";
import { withLlmLane } from "../llm/lane.js";
import { createLlmRecorder } from "../llm/recorder.js";
import { getLlmProvider, isLocalProvider } from "../llm/registry.js";
import {
  type ResolvedTaskCall,
  resolveTaskCall,
  resolveTaskModel,
} from "../llm/task-profiles.js";
import { contextWindowFor, estimatePromptTokens } from "../llm/token-budget.js";
import { getMlxLlmModel, MLX_LLM_PROVIDER_ID } from "../mlx-llm/constants.js";
import { isMlxLlmModelDownloaded } from "../mlx-llm/models.js";
import { stripModelPrefix } from "../model-id.js";
import { getOwnServer } from "../own-servers.js";
import { createChatModel } from "../providers.js";
import {
  createActionFenceFilter,
  dedupeProposals,
  executeChatAction,
  extractActionProposals,
  isFolderAutoAllowed,
} from "./actions.js";
import { createAskTools } from "./chat-tools.js";
import { extractAndSanitizeCitations } from "./citations.js";
import { type AskContextDeps, buildAskContext } from "./context-builder.js";
import { type ChatProfile, chatProfile } from "./profile.js";
import { buildChatSystemPrompt } from "./prompts.js";
import type { TurnResult, TurnScope } from "./types.js";

const log = createAppLogger("chat-engine");

const COLD_TIMEOUT_MS = 120_000;

export type ChatGateReason =
  | "no_model"
  | "provider_not_ready"
  | "model_missing";

export class ChatGateError extends Error {
  constructor(
    readonly reason: ChatGateReason,
    message: string,
  ) {
    super(message);
    this.name = "ChatGateError";
  }
}

/** Verify a model is configured and ready before starting an Ask turn. */
export async function checkChatGate(): Promise<{
  provider: string;
  modelId: string;
}> {
  let target: { provider: string; modelId: string };
  try {
    target = await resolveTaskModel("meetingChat");
  } catch (err) {
    throw new ChatGateError("no_model", errorMessage(err));
  }
  const provider = getLlmProvider(target.provider);
  if (!provider) {
    throw new ChatGateError(
      "no_model",
      `The provider "${target.provider}" is unknown.`,
    );
  }
  if (target.provider === MLX_LLM_PROVIDER_ID) {
    const def = getMlxLlmModel(
      stripModelPrefix(MLX_LLM_PROVIDER_ID, target.modelId),
    );
    if (!def) {
      throw new ChatGateError(
        "no_model",
        "The local model is not in the list.",
      );
    }
    if (!isMlxLlmModelDownloaded(def)) {
      throw new ChatGateError(
        "model_missing",
        `${def.displayName} is not downloaded.`,
      );
    }
  } else if (provider.ownServer) {
    const server = parseServerModelId(target.modelId);
    if (!server || !getOwnServer(server.serverId)) {
      throw new ChatGateError(
        "provider_not_ready",
        "The server of the model is not in the list.",
      );
    }
  } else if (!isLocalProvider(target.provider) && !getApiKey(target.provider)) {
    throw new ChatGateError(
      "provider_not_ready",
      `No API key is set for ${target.provider}.`,
    );
  }
  return target;
}

/**
 * Remember if the local MLX binary in use rejects `stream: true`
 * (older prebuilt binaries before streaming support). Reset in tests.
 */
let mlxStreamUnsupported = false;

export function resetMlxStreamFallbackForTest(): void {
  mlxStreamUnsupported = false;
}

function isStreamUnsupportedError(err: unknown): boolean {
  const seen = new Set<unknown>();
  const stack: unknown[] = [err];
  while (stack.length > 0) {
    const cur = stack.pop();
    if (!cur || seen.has(cur)) continue;
    seen.add(cur);
    if (typeof cur === "string") {
      if (cur.toLowerCase().includes("stream is not supported")) return true;
      continue;
    }
    if (typeof cur === "object") {
      const obj = cur as Record<string, unknown>;
      for (const k of ["message", "responseBody", "reason", "detail"]) {
        if (
          typeof obj[k] === "string" &&
          obj[k].toLowerCase().includes("stream is not supported")
        ) {
          return true;
        }
      }
      if (obj.cause) stack.push(obj.cause);
      if (Array.isArray(obj.errors)) stack.push(...obj.errors);
      if (obj.lastError) stack.push(obj.lastError);
    }
  }
  return false;
}

/** Build real multi-turn conversation messages within the history budget. */
export function buildHistoryMessages(
  history: readonly ChatMessage[],
  profile: ChatProfile,
): { messages: ModelMessage[]; droppedTurns: number } {
  const clean = history.filter((m) => m.content.trim().length > 0);
  // Pair user/assistant turns cleanly, keeping up to `profile.historyTurns`.
  const maxMsgs = profile.historyTurns * 2;
  const sliced = clean.slice(-maxMsgs);
  let start = 0;
  const estimate = (msgs: readonly ChatMessage[]) =>
    msgs.reduce((sum, m) => sum + estimatePromptTokens(m.content) + 6, 0);
  while (
    start < sliced.length &&
    estimate(sliced.slice(start)) > profile.historyBudget
  ) {
    // Drop whole user+assistant pairs from the oldest end when possible.
    start +=
      sliced[start]?.role === "user" && sliced[start + 1]?.role === "assistant"
        ? 2
        : 1;
  }
  const kept = sliced.slice(start);
  const droppedTurns = Math.ceil((clean.length - kept.length) / 2);
  return {
    messages: kept.map((m) => ({
      role: m.role,
      content: m.content,
    })),
    droppedTurns,
  };
}

export interface AskEngineDeps {
  resolveTaskCall?: (taskId: "meetingChat") => Promise<ResolvedTaskCall>;
  createModel?: (
    provider: string,
    modelId: string,
    opts?: { task?: "meetingChat"; sampling?: Record<string, unknown> },
  ) => Promise<LanguageModel>;
  streamText?: typeof streamText;
  generateText?: typeof generateText;
  contextDeps?: AskContextDeps;
}

export interface AskTurnInput {
  db: DatabaseSync;
  threadId: string;
  scope: ChatScope;
  question: string;
  history: readonly ChatMessage[];
  signal: AbortSignal;
  now?: number;
  onEvent?: (event: ChatStreamEvent) => void;
  deps?: AskEngineDeps;
}

let chatCallsCount = 0;

export async function runAskTurn(input: AskTurnInput): Promise<TurnResult> {
  const startedAt = Date.now();
  const now = input.now ?? startedAt;
  const deps = input.deps ?? {};
  const turnScope: TurnScope = {
    kind: input.scope.kind,
    id: input.scope.kind === "all" ? null : input.scope.id,
  };

  const resolved = await (deps.resolveTaskCall ?? resolveTaskCall)(
    "meetingChat",
  );
  const isLocal = isLocalProvider(resolved.provider);
  const contextWindow = contextWindowFor(resolved.provider, resolved.modelId);
  const profile = chatProfile({
    modelId: resolved.modelId,
    isLocal,
    contextWindow,
  });
  const maxOutputTokens = Math.min(
    resolved.maxOutputTokens,
    profile.maxOutputTokens,
  );

  const recorder = createLlmRecorder(input.db);
  const runId = randomUUID();
  recorder.startRun({
    id: runId,
    scope: "chat",
    scopeId: input.threadId,
    kind: "meetingChat",
    startedBy: "chat",
    graphVersion: 1,
    startedAt: now,
  });

  let runClosed = false;
  const finishRun = (
    status: "succeeded" | "failed" | "cancelled",
    detail?: { errorKind?: string; errorDetail?: string; result?: unknown },
  ) => {
    if (runClosed) return;
    runClosed = true;
    recorder.finishRun(runId, status, {
      errorKind: detail?.errorKind ?? null,
      errorDetail: detail?.errorDetail ?? null,
      result: detail?.result ?? null,
      lostRecords: 0,
      finishedAt: Date.now(),
    });
  };

  try {
    const ctx = await buildAskContext({
      db: input.db,
      scope: turnScope,
      question: input.question,
      history: input.history,
      profile,
      now,
      signal: input.signal,
      onStatus: (stage, detail) =>
        input.onEvent?.({ type: "status", stage, detail: detail ?? null }),
      ...(deps.contextDeps ? { deps: deps.contextDeps } : {}),
    });

    const initialCites = ctx.sources.allCites();
    if (initialCites.length > 0) {
      input.onEvent?.({ type: "sources", cites: initialCites });
    }

    const todayIso = new Date(now).toISOString().slice(0, 10);
    const system = buildChatSystemPrompt({
      todayIso,
      scopeHeading: ctx.scopeHeading,
      staticContext: ctx.staticContext,
      agentic: profile.mode === "agentic",
      hasActions: ctx.actionRegistry !== null,
    });

    const { messages: historyMsgs, droppedTurns } = buildHistoryMessages(
      input.history,
      profile,
    );
    const userPrompt = ctx.dynamicContext.trim()
      ? `RELEVANT SOURCES FOR THIS QUESTION:\n${ctx.dynamicContext.trim()}\n\nUSER QUESTION:\n${input.question.trim()}`
      : input.question.trim();

    const modelMessages: ModelMessage[] = [
      ...historyMsgs,
      { role: "user", content: userPrompt },
    ];

    const steps: ChatTraceStep[] = [...ctx.steps];
    const toolProposals: ChatActionProposalBlock[] = [];
    const tools =
      profile.mode === "agentic"
        ? createAskTools({
            db: input.db,
            scope: turnScope,
            sources: ctx.sources,
            signal: input.signal,
            steps,
            onStatus: (stage, detail) =>
              input.onEvent?.({ type: "status", stage, detail }),
            onSources: (cites: ChatCite[]) =>
              input.onEvent?.({ type: "sources", cites }),
            actionRegistry: ctx.actionRegistry,
            collectedProposals: toolProposals,
            ...(deps.contextDeps ? { deps: deps.contextDeps } : {}),
          })
        : undefined;

    input.onEvent?.({ type: "status", stage: "thinking", detail: null });

    const model = await (deps.createModel ?? createChatModel)(
      resolved.provider,
      resolved.modelId,
      {
        task: "meetingChat",
        sampling: resolved.samplingParams,
      },
    );

    const cold = chatCallsCount === 0;
    const callTimeoutMs = cold
      ? Math.max(COLD_TIMEOUT_MS, resolved.timeoutMs)
      : resolved.timeoutMs;
    const callController = new AbortController();
    const timeoutTimer = setTimeout(
      () =>
        callController.abort(new DOMException("Ask timeout", "TimeoutError")),
      callTimeoutMs,
    );
    const onParentAbort = () => callController.abort(input.signal.reason);
    if (input.signal.aborted) {
      callController.abort(input.signal.reason);
    } else {
      input.signal.addEventListener("abort", onParentAbort, { once: true });
    }

    const stepKey = "ask";
    recorder.startStep(runId, { key: stepKey, node: "chatAnswer" });
    recorder.startAttempt({ runId, stepKey });

    let rawText = "";
    let finishReason = "stop";
    let inputTokens: number | null = null;
    let outputTokens: number | null = null;
    let cachedTokens: number | null = null;
    let queuedMs = 0;
    const callStart = Date.now();

    const doStream = deps.streamText ?? streamText;
    const doGenerate = deps.generateText ?? generateText;

    const runNonStreaming = async (): Promise<void> => {
      const res = await doGenerate({
        model,
        system,
        messages: modelMessages,
        temperature: resolved.temperature,
        ...(resolved.topP !== undefined ? { topP: resolved.topP } : {}),
        maxOutputTokens,
        ...(tools ? { tools, stopWhen: stepCountIs(profile.maxSteps) } : {}),
        abortSignal: callController.signal,
      });
      rawText = res.text;
      finishReason = res.finishReason ?? "stop";
      inputTokens =
        res.totalUsage?.inputTokens ?? res.usage?.inputTokens ?? null;
      outputTokens =
        res.totalUsage?.outputTokens ?? res.usage?.outputTokens ?? null;
      cachedTokens =
        res.totalUsage?.inputTokenDetails?.cacheReadTokens ??
        res.usage?.inputTokenDetails?.cacheReadTokens ??
        null;
      if (rawText) {
        const filter = createActionFenceFilter();
        const visible = filter.push(rawText) + filter.flush();
        if (visible) {
          input.onEvent?.({ type: "delta", text: visible });
        }
      }
    };

    const runStreaming = async (): Promise<void> => {
      const actionFilter = createActionFenceFilter();
      const result = doStream({
        model,
        system,
        messages: modelMessages,
        temperature: resolved.temperature,
        ...(resolved.topP !== undefined ? { topP: resolved.topP } : {}),
        maxOutputTokens,
        ...(tools ? { tools, stopWhen: stepCountIs(profile.maxSteps) } : {}),
        abortSignal: callController.signal,
      });
      let streamErr: unknown = null;
      for await (const part of result.fullStream) {
        if (part.type === "text-delta" && part.text) {
          rawText += part.text;
          const visible = actionFilter.push(part.text);
          if (visible) {
            input.onEvent?.({ type: "delta", text: visible });
          }
        } else if (part.type === "tool-call") {
          input.onEvent?.({
            type: "status",
            stage: "tool",
            detail: part.toolName,
          });
        } else if (part.type === "error") {
          streamErr = part.error;
        } else if (part.type === "finish") {
          finishReason = part.finishReason ?? "stop";
          inputTokens = part.totalUsage?.inputTokens ?? null;
          outputTokens = part.totalUsage?.outputTokens ?? null;
          cachedTokens =
            part.totalUsage?.inputTokenDetails?.cacheReadTokens ?? null;
        }
      }
      const tail = actionFilter.flush();
      if (tail) {
        input.onEvent?.({ type: "delta", text: tail });
      }
      if (streamErr && rawText.length === 0) {
        throw streamErr;
      }
    };

    try {
      await withLlmLane(
        resolved.provider,
        resolved.modelId,
        {
          cls: "interactive",
          taskId: "meetingChat",
          signal: callController.signal,
          onQueued: ({ waitedMs }) => {
            queuedMs = waitedMs;
          },
        },
        async () => {
          const skipStream =
            resolved.provider === MLX_LLM_PROVIDER_ID && mlxStreamUnsupported;
          if (skipStream) {
            await runNonStreaming();
            return;
          }
          try {
            await runStreaming();
          } catch (err) {
            if (
              resolved.provider === MLX_LLM_PROVIDER_ID &&
              rawText.length === 0 &&
              !callController.signal.aborted &&
              isStreamUnsupportedError(err)
            ) {
              log.info(
                "MLX worker does not support stream: true yet; falling back to non-streaming",
              );
              mlxStreamUnsupported = true;
              await runNonStreaming();
              return;
            }
            throw err;
          }
        },
      );
      chatCallsCount++;
    } catch (err) {
      const wasAborted = input.signal.aborted || callController.signal.aborted;
      // If user clicked Stop after partial text streamed, keep and save the partial answer.
      if (wasAborted && rawText.trim().length > 0 && input.signal.aborted) {
        finishReason = "stop";
      } else {
        const msg = errorMessage(err);
        recorder.recordCall({
          runId,
          unitKey: stepKey,
          node: "chatAnswer",
          retryReason: null,
          provider: resolved.provider,
          modelRequested: resolved.modelId,
          modelServed: null,
          instructions: system,
          messages: historyMsgs
            .filter((m) => m.role === "user" || m.role === "assistant")
            .map((m) => ({
              role: m.role as "user" | "assistant",
              content: typeof m.content === "string" ? m.content : "",
            }))
            .concat([{ role: "user", content: userPrompt }]),
          schema: { name: "markdown_chat", version: 1, json: {} },
          params: {
            topLevel: {
              temperature: resolved.temperature,
              max_tokens: maxOutputTokens,
            },
            extraBody: resolved.samplingParams,
            dropped: resolved.droppedKeys,
            source: resolved.source,
            capturedFrom: "sdk_request",
            warnings: [],
            structuredMode: "prompt_only",
          },
          rawText: rawText || null,
          parsed: null,
          reasoningChars: null,
          finishUnified: "error",
          finishRaw: null,
          usage: {
            input: inputTokens,
            output: outputTokens,
            reasoning: null,
            cached: cachedTokens,
          },
          queuedMs,
          latencyMs: Date.now() - callStart,
          errorKind: wasAborted ? "cancelled" : "provider_unavailable",
          errorDetail: msg,
          startedAt: callStart,
          finishedAt: Date.now(),
        });
        recorder.finishStep(
          runId,
          stepKey,
          wasAborted ? "cancelled" : "failed",
          {
            kind: wasAborted ? "cancelled" : "error",
            detail: msg,
          },
        );
        finishRun(wasAborted ? "cancelled" : "failed", {
          errorKind: wasAborted ? "cancelled" : "error",
          errorDetail: msg,
        });
        throw err;
      }
    } finally {
      clearTimeout(timeoutTimer);
      input.signal.removeEventListener("abort", onParentAbort);
    }

    const latencyMs = Date.now() - callStart;
    const abortedPartial = input.signal.aborted;
    const extracted = extractActionProposals(
      rawText,
      ctx.actionRegistry,
      input.db,
      turnScope,
    );
    const proposals = abortedPartial
      ? []
      : dedupeProposals([...extracted.proposals, ...toolProposals]);

    for (const p of proposals) {
      if (!isFolderAutoAllowed(input.db, p.project_folder_id)) continue;
      try {
        executeChatAction(input.db, p, Date.now());
        p.status = "applied";
        p.auto_applied = true;
        p.error = null;
      } catch (err) {
        p.status = "failed";
        p.error = errorMessage(err);
      }
    }

    const sanitized = extractAndSanitizeCitations(
      extracted.cleanedText,
      ctx.sources,
    );
    const markdownText = sanitized.markdown.trim();
    const content =
      markdownText || proposals.map((p) => p.summary).join("\n") || "";

    steps.push({
      stage: "answer",
      name: profile.mode,
      rows: sanitized.cites.length,
      ms: latencyMs,
      note: abortedPartial ? "stopped" : null,
    });

    recorder.recordCall({
      runId,
      unitKey: stepKey,
      node: "chatAnswer",
      retryReason: null,
      provider: resolved.provider,
      modelRequested: resolved.modelId,
      modelServed: null,
      instructions: system,
      messages: [
        ...historyMsgs.map((m) => ({
          role: m.role as "user" | "assistant",
          content: typeof m.content === "string" ? m.content : "",
        })),
        { role: "user", content: userPrompt },
      ],
      schema: { name: "markdown_chat", version: 1, json: {} },
      params: {
        topLevel: {
          temperature: resolved.temperature,
          max_tokens: maxOutputTokens,
        },
        extraBody: resolved.samplingParams,
        dropped: resolved.droppedKeys,
        source: resolved.source,
        capturedFrom: "sdk_request",
        warnings: [],
        structuredMode: "prompt_only",
      },
      rawText,
      parsed: { content, cites: sanitized.labels },
      reasoningChars: null,
      finishUnified: finishReason === "length" ? "length" : "stop",
      finishRaw: finishReason,
      usage: {
        input: inputTokens,
        output: outputTokens,
        reasoning: null,
        cached: cachedTokens,
      },
      queuedMs,
      latencyMs,
      errorKind: null,
      errorDetail: null,
      startedAt: callStart,
      finishedAt: Date.now(),
    });
    recorder.finishStep(
      runId,
      stepKey,
      abortedPartial ? "cancelled" : "succeeded",
    );
    finishRun(abortedPartial ? "cancelled" : "succeeded", {
      result: { cites: sanitized.labels.length },
    });

    const sourceTokens =
      estimatePromptTokens(ctx.staticContext) +
      estimatePromptTokens(ctx.dynamicContext);

    const blocks: ChatBlock[] = [];
    if (markdownText.length > 0 || proposals.length === 0) {
      blocks.push({
        kind: "markdown",
        text: sanitized.markdown,
        cites: sanitized.labels,
      });
    }
    blocks.push(...proposals);

    return {
      blocks,
      content,
      cites: sanitized.cites,
      trace: {
        scope: input.scope,
        intent: null,
        router: "skipped",
        steps,
        calls: 1,
        sources_dropped: [],
        history_turns_dropped: droppedTurns,
        source_tokens: sourceTokens,
      },
      modelId: resolved.modelId,
      provider: resolved.provider,
      runId,
      ms: Date.now() - startedAt,
    };
  } catch (err) {
    const aborted = input.signal.aborted;
    finishRun(aborted ? "cancelled" : "failed", {
      errorKind: aborted ? "cancelled" : "error",
      errorDetail: errorMessage(err),
    });
    throw err;
  }
}
