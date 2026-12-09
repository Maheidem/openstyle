import type { GroqLanguageModelChatOptions } from "@ai-sdk/groq";
import type { PostProcessParams } from "@openstyle/stt";
import type { CleanupSampling } from "@openstyle/validations";
import { parseServerModelId, SERVER_PROVIDER_ID } from "@openstyle/validations";
import type { LanguageModel } from "ai";
import { wrapLanguageModel } from "ai";
import {
  MLX_LLM_PREFIX_CACHE_HEADER,
  MLX_LLM_PROVIDER_ID,
} from "../mlx-llm/constants.js";
import { stripModelPrefix } from "../model-id.js";
import { getOwnServer } from "../own-servers.js";
import { traceLlmFetch } from "../trace.js";
import { llamaCppCompletionFetch } from "./llamacpp-completion.js";

/** The provider-options shape accepted by the cleanup `generateText` call. */
type CleanupProviderOptions = NonNullable<PostProcessParams["providerOptions"]>;

/**
 * Per-task context threaded into `createModel` (specs/llm-task-profiles.md
 * §8.1). `sampling` is the resolver's already-merged verbatim sampling object
 * (§8.3) — only the `server` and `local-mlx-llm` entries read it; every
 * other provider ignores the parameter entirely.
 */
export interface LlmTaskContext {
  task: string;
  sampling: Record<string, unknown>;
  /**
   * Keys the LLM gateway forces onto the body after the sampling merge
   * (specs/meeting-enhance-agentic.md 5.5.2). Only the `server` and
   * `local-mlx-llm` entries read it.
   */
  gatewayOverrides?: GatewayOverrides;
  /**
   * Extra top-level body keys for a gateway (OpenRouter): the routing
   * requirement and the reasoning switch. Only the `openrouter` entry reads it.
   */
  bodyExtra?: Record<string, unknown>;
  /**
   * Called with the parsed request body exactly as it goes on the wire, after
   * every merge. The gateway reads it for the param ledger. Only the wrappers
   * above call it; it never throws into the request.
   */
  onRequestBody?: (body: unknown) => void;
  /**
   * The call sends no tools (a structured step). An own server may add tools
   * of its own to every request (oMLX with MCP tools did, and the model called
   * one instead of answering). The `server` entry then sends `tool_choice:
   * "none"`.
   */
  noTools?: boolean;
  /**
   * false: no prefix cache header for a `cleanup` model. The dictation polish
   * and tone stages use it, so their prompts do not replace the one cached
   * cleanup prefix in the worker (specs/dictation-pipeline.md 4.6).
   */
  prefixCache?: boolean;
}

/** One group of body keys that the gateway sets or removes. */
export interface GatewayOverridePart {
  /** Top-level keys to set. */
  set?: Record<string, unknown>;
  /** Keys to write into `chat_template_kwargs`. */
  chatTemplateKwargs?: Record<string, unknown>;
  /** Top-level keys to delete. */
  remove?: readonly string[];
  /** Keys to delete from `chat_template_kwargs`. */
  removeChatTemplateKwargs?: readonly string[];
}

/**
 * Rank 1 of the precedence in 5.5.2. `force` always wins (the length route).
 * `bounded` wins over the task seed but not over a key the user preset sets
 * (`presetSet`). Applied after the sampling merge.
 */
export interface GatewayOverrides {
  force?: GatewayOverridePart;
  bounded?: GatewayOverridePart;
  /**
   * llama.cpp only: send the request as template + `/v1/completions`, so the
   * JSON grammar applies from the first token (`llamacpp-completion.ts`).
   */
  llamaCppCompletion?: boolean;
  /**
   * The room left in the context window after the prompt. A preset
   * `max_tokens` (a floor) never lifts the body above it, so a preset that
   * names the whole window cannot make the model refuse every call. The value
   * the caller computed stays: the context guard has checked that it fits.
   */
  maxTokensCeiling?: number;
  presetSet?: {
    topLevel?: readonly string[];
    chatTemplateKwargs?: readonly string[];
  };
}

/**
 * A cleanup/post-processing LLM backend. Mirrors the transcription
 * `TranscriptionProvider` shape: adding a provider is a single descriptor in
 * the registry below. Provider SDKs are imported lazily inside `createModel`
 * so pulling in this module at boot doesn't eagerly evaluate every `@ai-sdk/*`
 * package.
 */
/**
 * The OpenRouter endpoint. An E2E run (`OPENSTYLE_E2E=1`) can point it at a
 * fake server with `OPENSTYLE_E2E_OPENROUTER_URL`, so a cloud provider can be
 * tested without the network. Outside an E2E run the variable is ignored.
 */
function openRouterBaseUrl(): string {
  const fake = process.env.OPENSTYLE_E2E_OPENROUTER_URL;
  return process.env.OPENSTYLE_E2E === "1" && fake
    ? fake
    : "https://openrouter.ai/api/v1";
}

export interface LlmProvider {
  readonly providerId: string;
  /**
   * No API key and verbatim sampling (the whole preset object goes on the
   * wire). Set for `server` and `local-mlx-llm`.
   */
  readonly local?: boolean;
  /**
   * The model id names a row in the own-server list (`<serverId>/<model>`).
   * Set only for `server`. The lane key and the override check read it.
   */
  readonly ownServer?: boolean;
  /**
   * Build (or return a cached) chat model. `modelId` is already stripped of the
   * provider prefix for prefixed providers; `apiKey` is `"local"` for local
   * providers. `taskContext` (§8.1) carries the resolver's per-task sampling
   * params; only the `server` and `openrouter` entries read it.
   */
  createModel(
    modelId: string,
    apiKey: string,
    taskContext?: LlmTaskContext,
  ): Promise<LanguageModel> | LanguageModel;
  /** Per-model provider options merged into the cleanup `generateText` call.
   *  `reasoningEnabled` (§6.4, §7.3) comes from the resolved task profile. */
  providerOptions?(
    modelId: string,
    reasoningEnabled: boolean,
  ): CleanupProviderOptions | undefined;
  /** Warm the connection while the user is still speaking. */
  prewarm?(modelId: string): void;
}

/**
 * Reasoning-mode flags for Groq models that would otherwise emit visible
 * chain-of-thought or spend latency on reasoning we don't want during cleanup.
 *
 * Task-aware (specs/llm-task-profiles.md §7.3): `reasoningEnabled` comes from
 * the resolved task profile (§6.4), not a cleanup-only assumption. The
 * `false` branch stays **per-family** — `qwen/qwen3-32b` keeps `"none"`,
 * `openai/gpt-oss-{20b,120b}` keep `"low"` — because those are not the same
 * value; collapsing both families to one constant would silently downgrade
 * gpt-oss's reasoning effort from `"low"` to `"none"` for every v1 task
 * (all default `reasoningEnabled: false`) with no UI interaction and no
 * changelog-worthy intent behind it. `reasoningEnabled: false` reproduces
 * today's exact behavior for both model families, byte for byte; the `true`
 * branch (`"medium"` for both) is new and reachable only via a future task
 * profile or per-task override that sets `reasoningEnabled: true`.
 */
export function groqCleanupProviderOptions(
  modelId: string,
  reasoningEnabled: boolean,
): { groq: GroqLanguageModelChatOptions } | undefined {
  const shortId = stripModelPrefix("groq", modelId);

  switch (shortId) {
    case "qwen/qwen3-32b":
    // Qwen 3.8 27B takes reasoning_effort none / default / low / medium / high
    // (console.groq.com/docs/reasoning, 2026-10-30).
    case "qwen/qwen3.8-27b":
      return {
        groq: {
          reasoningFormat: "hidden",
          reasoningEffort: reasoningEnabled ? "medium" : "none",
        },
      };
    case "openai/gpt-oss-20b":
    case "openai/gpt-oss-120b":
      return {
        groq: {
          reasoningFormat: "hidden",
          reasoningEffort: reasoningEnabled ? "medium" : "low",
        },
      };
    default:
      return undefined;
  }
}

/**
 * Merge user-chosen sampling parameters into an outgoing chat-completions body.
 *
 * `top_k`, `min_p`, `repetition_penalty` and `chat_template_kwargs` have no
 * route through the AI SDK — `topK` is dropped with an `unsupported` warning
 * and `providerOptions` silently strips keys its schema doesn't know — so they
 * are written onto the wire body instead.
 *
 * The sampling params are spread LAST so they win over what the SDK built:
 * cleanup hardcodes `temperature: 0`, and reversing the order would silently
 * discard the user's temperature. Anything that isn't a JSON object is
 * returned untouched, so a surprise body shape degrades to "send as-is".
 */
export function mergeSamplingIntoBody(
  body: string,
  sampling: CleanupSampling,
  gatewayOverrides?: GatewayOverrides,
): string {
  try {
    const parsed: unknown = JSON.parse(body);
    if (
      typeof parsed !== "object" ||
      parsed === null ||
      Array.isArray(parsed)
    ) {
      return body;
    }
    const merged: Record<string, unknown> = { ...parsed, ...sampling };

    // max_tokens is a floor, not a cap. The user sets it to give a thinking
    // model room to reason; the caller computes it from the input length. Every
    // server path shares this fetch, and a task can need a bigger budget than
    // cleanup -- a literal override tuned for cleanup would silently cut its
    // output short.
    if (typeof sampling.max_tokens === "number") {
      const computed = (parsed as { max_tokens?: unknown }).max_tokens;
      merged.max_tokens =
        typeof computed === "number"
          ? Math.max(computed, sampling.max_tokens)
          : sampling.max_tokens;
      const ceiling = gatewayOverrides?.maxTokensCeiling;
      if (ceiling !== undefined && typeof merged.max_tokens === "number") {
        const own = typeof computed === "number" ? computed : 0;
        merged.max_tokens = Math.min(merged.max_tokens, Math.max(ceiling, own));
      }
    }

    if (gatewayOverrides) applyGatewayOverrides(merged, gatewayOverrides);

    return JSON.stringify(merged);
  } catch {
    return body;
  }
}

/**
 * Second pass of the merge (5.5.2): the gateway keys beat the user preset.
 * `bounded` first, and it skips a key the preset sets; `force` last, and it
 * never skips.
 */
function applyGatewayOverrides(
  merged: Record<string, unknown>,
  overrides: GatewayOverrides,
): void {
  const topSkip = new Set(overrides.presetSet?.topLevel ?? []);
  const kwargsSkip = new Set(overrides.presetSet?.chatTemplateKwargs ?? []);

  const apply = (
    part: GatewayOverridePart,
    skipTop: ReadonlySet<string>,
    skipKwargs: ReadonlySet<string>,
  ): void => {
    for (const [key, value] of Object.entries(part.set ?? {})) {
      if (!skipTop.has(key)) merged[key] = value;
    }
    for (const key of part.remove ?? []) {
      if (!skipTop.has(key)) delete merged[key];
    }
    const kwargsInput = merged.chat_template_kwargs;
    const kwargs: Record<string, unknown> =
      typeof kwargsInput === "object" &&
      kwargsInput !== null &&
      !Array.isArray(kwargsInput)
        ? { ...(kwargsInput as Record<string, unknown>) }
        : {};
    for (const [key, value] of Object.entries(part.chatTemplateKwargs ?? {})) {
      if (!skipKwargs.has(key)) kwargs[key] = value;
    }
    for (const key of part.removeChatTemplateKwargs ?? []) {
      if (!skipKwargs.has(key)) delete kwargs[key];
    }
    if (Object.keys(kwargs).length > 0) merged.chat_template_kwargs = kwargs;
    else delete merged.chat_template_kwargs;
  };

  const none = new Set<string>();
  if (overrides.bounded) apply(overrides.bounded, topSkip, kwargsSkip);
  if (overrides.force) apply(overrides.force, none, none);
}

/** Parse a request body for the ledger hook. Never throws. */
function reportBody(
  body: unknown,
  onRequestBody: ((body: unknown) => void) | undefined,
): void {
  if (!onRequestBody || typeof body !== "string") return;
  try {
    onRequestBody(JSON.parse(body));
  } catch {
    // Reporting only: a bad body or a throwing hook never fails the request.
  }
}

/**
 * A `fetch` wrapper for `createOpenAI` that rewrites the request body with the
 * user's sampling params. The SDK's `postToApi` hands the body over as an
 * already-serialized JSON string, hence the parse/merge/stringify round trip.
 *
 * It also writes the trace-log entry for this boundary, and does so *after* the
 * merge — this is the only place that sees the body exactly as it goes on the
 * wire, sampling params included. With no sampling configured the body is
 * passed through byte-for-byte and only the trace is written.
 *
 * `opts` carries the gateway's second pass and its body hook; without them the
 * behavior is the one dictation cleanup relies on.
 */
export function createSamplingFetch(
  sampling: CleanupSampling,
  opts: {
    gatewayOverrides?: GatewayOverrides;
    onRequestBody?: (body: unknown) => void;
  } = {},
): typeof globalThis.fetch {
  const merges =
    Object.keys(sampling).length > 0 || opts.gatewayOverrides !== undefined;
  return (input, init) => {
    if (!merges || typeof init?.body !== "string") {
      reportBody(init?.body, opts.onRequestBody);
      return traceLlmFetch(input, init);
    }
    const body = mergeSamplingIntoBody(
      init.body,
      sampling,
      opts.gatewayOverrides,
    );
    reportBody(body, opts.onRequestBody);
    if (opts.gatewayOverrides?.llamaCppCompletion) {
      return llamaCppCompletionFetch(input, { ...init, body });
    }
    return traceLlmFetch(input, { ...init, body });
  };
}

/**
 * A `fetch` wrapper that adds top-level keys to the body (OpenRouter routing
 * and reasoning). The keys win over what the SDK built. Anything that is not a
 * JSON object is sent untouched.
 */
function createExtraBodyFetch(
  extra: Record<string, unknown>,
  onRequestBody: ((body: unknown) => void) | undefined,
): typeof globalThis.fetch {
  return (input, init) => {
    let body = init?.body;
    if (typeof body === "string") {
      try {
        const parsed: unknown = JSON.parse(body);
        if (
          typeof parsed === "object" &&
          parsed !== null &&
          !Array.isArray(parsed)
        ) {
          body = JSON.stringify({ ...parsed, ...extra });
        }
      } catch {
        // Send the body as it is.
      }
    }
    reportBody(body, onRequestBody);
    return traceLlmFetch(input, { ...init, body });
  };
}

/** Adds `tool_choice: "none"` to a JSON request body that holds no `tools`. */
function withToolChoiceNone(
  inner: typeof globalThis.fetch,
): typeof globalThis.fetch {
  return (async (input, init) => {
    if (typeof init?.body === "string") {
      try {
        const body = JSON.parse(init.body) as Record<string, unknown>;
        if (body.tools === undefined && body.tool_choice === undefined) {
          return inner(input, {
            ...init,
            body: JSON.stringify({ ...body, tool_choice: "none" }),
          });
        }
      } catch {
        // Not JSON: send as it is.
      }
    }
    return inner(input, init);
  }) as typeof globalThis.fetch;
}

/** The sampling fetch of an OpenAI-style local engine, from the task context. */
function taskSamplingFetch(
  taskContext: LlmTaskContext | undefined,
): typeof globalThis.fetch {
  return createSamplingFetch((taskContext?.sampling ?? {}) as CleanupSampling, {
    ...(taskContext?.gatewayOverrides
      ? { gatewayOverrides: taskContext.gatewayOverrides }
      : {}),
    ...(taskContext?.onRequestBody
      ? { onRequestBody: taskContext.onRequestBody }
      : {}),
  });
}

/**
 * Gemini 3.5 Flash-Lite, Gemini 3.6 and later (Gemini 3.8, Gemini 4) ignore
 * `temperature`, `top_p` and `top_k`, and the Gemini API will answer HTTP 400
 * to them in a later generation (ai.google.dev/gemini-api/docs/
 * whats-new-gemini-3.6, "Sampling parameter deprecation").
 */
export function googleIgnoresSampling(modelId: string): boolean {
  return /^gemini-(?:3\.(?:[5-9]|\d{2,})\b|[4-9])/.test(modelId);
}

/** Drop the sampling parameters from every call to the model. */
function withoutSampling(model: LanguageModel): LanguageModel {
  if (typeof model === "string") return model;
  return wrapLanguageModel({
    model,
    middleware: {
      transformParams: async ({ params }) => ({
        ...params,
        temperature: undefined,
        topP: undefined,
        topK: undefined,
      }),
    },
  });
}

const PROVIDERS: LlmProvider[] = [
  {
    providerId: "openai",
    createModel: async (modelId, apiKey) => {
      const { createOpenAI } = await import("@ai-sdk/openai");
      return createOpenAI({ apiKey }).chat(modelId);
    },
  },
  {
    providerId: "groq",
    // Uses the cached, keep-alive Groq client which resolves its own key.
    createModel: async (modelId) => {
      const { getGroqChatModel } = await import("../groq-http.js");
      return getGroqChatModel(modelId);
    },
    providerOptions: (modelId, reasoningEnabled) =>
      groqCleanupProviderOptions(modelId, reasoningEnabled),
    prewarm: (modelId) => {
      void import("../groq-http.js").then(({ prewarmGroqConnection }) =>
        prewarmGroqConnection(stripModelPrefix("groq", modelId)),
      );
    },
  },
  {
    providerId: "anthropic",
    createModel: async (modelId, apiKey) => {
      const { createAnthropic } = await import("@ai-sdk/anthropic");
      return createAnthropic({ apiKey }).chat(modelId);
    },
  },
  {
    providerId: "google",
    createModel: async (modelId, apiKey) => {
      const { createGoogle } = await import("@ai-sdk/google");
      const model = createGoogle({ apiKey }).chat(modelId);
      return googleIgnoresSampling(modelId) ? withoutSampling(model) : model;
    },
  },
  {
    providerId: "mistral",
    createModel: async (modelId, apiKey) => {
      const { createMistral } = await import("@ai-sdk/mistral");
      return createMistral({ apiKey }).chat(modelId);
    },
  },
  {
    // OpenRouter is an AI gateway exposing an OpenAI-compatible
    // chat-completions API. Model IDs are stored prefixed as
    // `openrouter/<vendor>/<model>` and stripped to `<vendor>/<model>` before
    // being handed to the gateway (see `PROVIDER_PREFIXED_CHAT_MODELS`).
    providerId: "openrouter",
    createModel: async (modelId, apiKey, taskContext) => {
      const { createOpenAI } = await import("@ai-sdk/openai");
      return createOpenAI({
        apiKey,
        baseURL: openRouterBaseUrl(),
        // Only the LLM gateway passes `bodyExtra`; dictation keeps the plain client.
        ...(taskContext?.bodyExtra
          ? {
              fetch: createExtraBodyFetch(
                taskContext.bodyExtra,
                taskContext.onRequestBody,
              ),
            }
          : {}),
      }).chat(modelId);
    },
  },
  {
    // Vercel AI Gateway — OpenAI-compatible chat-completions API. Model IDs are
    // `<vendor>/<model>` (e.g. `anthropic/claude-sonnet-5.5`), used as-is.
    providerId: "vercel",
    createModel: async (modelId, apiKey) => {
      const { createOpenAI } = await import("@ai-sdk/openai");
      return createOpenAI({
        apiKey,
        baseURL: "https://ai-gateway.vercel.sh/v1",
      }).chat(modelId);
    },
  },
  {
    // A server the user runs. The model id is `<serverId>/<model>` here: the
    // caller already stripped the `server/` prefix. The server row holds the
    // address and the optional key.
    providerId: SERVER_PROVIDER_ID,
    local: true,
    ownServer: true,
    createModel: async (modelId, _apiKey, taskContext) => {
      const { createOpenAI } = await import("@ai-sdk/openai");
      const target = parseServerModelId(modelId);
      const server = target ? getOwnServer(target.serverId) : null;
      if (!target || !server) {
        throw new Error(
          "This server is not in your list any more. Add it again under Models, then pick a model.",
        );
      }

      const baseURL = server.base_url.replace(/\/v1\/?$/, "");
      const apiKey = server.api_key || "local";

      // No more direct `cleanup_sampling` read here — the caller already
      // resolved this task's sampling params (`resolveTaskCall`,
      // specs/llm-task-profiles.md §8.3) and hands them in via
      // `taskContext.sampling`. A call site that doesn't pass `taskContext`
      // gets no sampling merge, same as an empty object.
      return createOpenAI({
        apiKey,
        baseURL: `${baseURL}/v1`,
        // Always intercepted: this wrapper is what writes the trace log, and
        // it is the only point that sees the final post-merge request body.
        // With no sampling configured it forwards the body untouched.
        fetch: taskContext?.noTools
          ? withToolChoiceNone(taskSamplingFetch(taskContext))
          : taskSamplingFetch(taskContext),
      }).chat(target.model);
    },
  },
  {
    // The built-in local MLX LLM (specs/local-mlx-llm.md 3.4). The model id
    // is the catalog id: the caller stripped the `local-mlx-llm/` prefix. The
    // worker serves an OpenAI-style API on 127.0.0.1, so the transport is the
    // one of an own server, with the same fetch wrapper.
    providerId: MLX_LLM_PROVIDER_ID,
    local: true,
    createModel: async (modelId, _apiKey, taskContext) => {
      const { createOpenAI } = await import("@ai-sdk/openai");
      const { ensureMlxLlmWorker, trackMlxLlmFetch } = await import(
        "../mlx-llm/server.js"
      );
      const { baseURL, hfId } = await ensureMlxLlmWorker(modelId);
      return createOpenAI({
        apiKey: "local",
        baseURL,
        // Cleanup, meetingChat, meetingEnhance, and meetingSummarize keep the KV
        // (and linear-attention ArraysCache) of the shared system prefix in the
        // worker prefix cache unless explicitly disabled (e.g. dictation polish).
        ...((taskContext?.task === "cleanup" ||
          taskContext?.task === "meetingChat" ||
          taskContext?.task === "meetingEnhance" ||
          taskContext?.task === "meetingSummarize") &&
        taskContext.prefixCache !== false
          ? { headers: { [MLX_LLM_PREFIX_CACHE_HEADER]: "on" } }
          : {}),
        fetch: trackMlxLlmFetch(modelId, taskSamplingFetch(taskContext)),
        // The worker reports the HF repo id as the served model.
      }).chat(hfId);
    },
  },
];

const providerMap = new Map(PROVIDERS.map((p) => [p.providerId, p]));

/**
 * Resolve a cleanup LLM provider by id, matching an exact id first and then
 * falling back to a prefix match (e.g. `"openai/gpt-4o-mini"` → `openai`).
 */
export function getLlmProvider(providerId: string): LlmProvider | null {
  const exact = providerMap.get(providerId);
  if (exact) return exact;
  for (const provider of PROVIDERS) {
    if (providerId.startsWith(provider.providerId)) return provider;
  }
  return null;
}

/** True when the provider id names a local engine that needs no API key. */
export function isLocalProvider(providerId: string): boolean {
  return getLlmProvider(providerId)?.local === true;
}

/** True when the model id of this provider names a row in the own-server list. */
export function isOwnServerProvider(providerId: string): boolean {
  return getLlmProvider(providerId)?.ownServer === true;
}
