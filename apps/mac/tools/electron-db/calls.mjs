// The structured calls of the Electron app to the language models, with a network that is not real:
// for random models, settings and answers, its profile, its request, and what it makes of the answer.
// openstyle-meetings/tests/calls.rs does the same and compares.
//
//   node calls.mjs <seed> <count>
import { registerHooks } from "node:module";
import { repo, server } from "./source.mjs";

// No local worker starts here.
registerHooks({
  load(url, context, next) {
    if (!url.endsWith("/mlx-llm/server.ts")) return next(url, context);
    const source = `
      export const ensureMlxLlmWorker = async (id) => ({ baseURL: "http://127.0.0.1:9/v1", hfId: "hf/" + id });
      export const trackMlxLlmFetch = (_, fetch) => fetch;`;
    return { format: "module", source, shortCircuit: true };
  },
});
process.env.OPENSTYLE_DB_PATH = ":memory:";
const { getDb, writeSetting } = await server("db.ts");
getDb().exec(`
  INSERT INTO api_keys (provider, key) VALUES ('openai', 'k-openai'), ('groq', 'k-groq'), ('openrouter', 'k-router'), ('vercel', 'k-vercel'), ('anthropic', 'k-anthropic'), ('google', 'k-google'), ('mistral', 'k-mistral');
  INSERT INTO own_servers (id, base_url, api_key, server_key) VALUES ('s', 'http://127.0.0.1:9', 'k-own', 'a');
`);

let seed = Number(process.argv[2] ?? 5);
const random = (n) => {
  seed = (seed * 48271) % 2147483647;
  return seed % n;
};
const pick = (list) => list[random(list.length)];
const some = (chance, make) => (random(100) < chance ? make() : undefined);

const MODELS = [
  ["local-mlx-llm", "local-mlx-llm/gemma-4-e2b-qat-4bit"],
  ["local-mlx-llm", "qwen3.8-27b-4bit"],
  ["server", "server/s/org/model"],
  ["server", "server/s/Qwen3.8-27B-8bit"],
  ["server", "server/s/gpt-5-mini"],
  ...[
    "gpt-4o-mini",
    "gpt-5-mini",
    "gpt-5.1",
    "gpt-6-luna",
    "gpt-5-chat-latest",
    "o4-mini",
  ].map((m) => ["openai", `openai/${m}`]),
  ...[
    "qwen/qwen3.8-27b",
    "openai/gpt-oss-20b",
    "openai/gpt-oss-120b",
    "llama-3.3-70b-versatile",
  ].map((m) => ["groq", m]),
  ...["openai/gpt-5-mini", "anthropic/claude-haiku-5.5"].flatMap((m) => [
    ["openrouter", `openrouter/${m}`],
    ["vercel", m],
  ]),
  ...[
    "sonnet-5-5",
    "opus-5-5",
    "haiku-5-5",
    "fable-5",
    "opus-4-6",
    "opus-4-7",
    "haiku-4-5",
    "opus-4-1",
    "3-haiku-20240307",
    "3-7-sonnet-latest",
  ].map((m) => ["anthropic", `claude-${m}`]),
  ...[
    "gemini-2.5-flash",
    "gemini-3-flash-preview",
    "gemini-3.8-pro",
    "gemini-4-flash",
    "gemma-3-27b-it",
  ].map((m) => ["google", `google/${m}`]),
  ...["mistral-small-latest", "mistral-large-4", "magistral-small-latest"].map(
    (m) => ["mistral", `mistral/${m}`],
  ),
];
const short = (provider, id) =>
  id.startsWith(`${provider}/`) ? id.slice(provider.length + 1) : id;

// The app keeps what models.dev said, so this is always the same object.
const registry = {};
let answer;
let template;
let caught;
globalThis.fetch = async (url, init) => {
  if (`${url}`.includes("models.dev"))
    return { ok: true, json: async () => registry };
  const headers = new Headers(init.headers);
  const key = ["authorization", "x-api-key", "x-goog-api-key"]
    .map((name) => headers.get(name))
    .find(Boolean);
  caught.push({
    url: `${url}`,
    key: key ?? null,
    beta: headers.get("anthropic-beta"),
    cache: headers.get("x-openstyle-prefix-cache"),
    body: JSON.parse(init.body),
  });
  // llama.cpp: the chat as text, behind a proxy at another place.
  if (`${url}`.endsWith("/apply-template")) {
    const found =
      template === "/apply-template" || `${url}`.includes("/upstream/");
    return found
      ? Response.json({ prompt: "<user>Hi" })
      : new Response("no", { status: 404 });
  }
  if (answer === "down") throw new TypeError("fetch failed");
  if (
    `${url}`.endsWith("/v1/completions") &&
    answer.status === 200 &&
    answer.body.id
  ) {
    const [first] = answer.body.choices ?? [];
    const choice = {
      text: first?.message.content ?? "",
      finish_reason: first?.finish_reason,
    };
    answer = { ...answer, body: { ...answer.body, choices: [choice] } };
  }
  return new Response(
    typeof answer.body === "string" ? answer.body : JSON.stringify(answer.body),
    {
      status: answer.status,
      headers: { "content-type": "application/json", ...answer.headers },
    },
  );
};

const profiles = await server("llm/model-profiles.ts");
const gateway = await server("llm/gateway.ts");
const { GatewayError } = await server("llm/gateway-errors.ts");
const schemas = await server("meetings/workflow/schemas.ts");

const STAGES =
  "decisions actionItems actionTiming keyPoints openQuestions overview".split(
    " ",
  );
const formatOf = (step, stage, sizeLimits) =>
  ({
    correctChunk: () => schemas.correctChunkStepSchema(["s1", "s2", "s1"]),
    identifySpeakers: () =>
      schemas.identifySpeakersStepSchema(["s1", "s2"], ["1", "2", "1"], {
        sizeLimits,
      }),
    summarize: () =>
      schemas.summaryStageStepSchema(stage, { sizeLimits, items: 3 }),
    suggestTags: () => schemas.MEETING_TAGS_STEP_SCHEMA,
    suggestTitle: () => schemas.meetingTitleStepSchema(sizeLimits, 80),
  })[step]();
/** An answer that fits the schema, and with some luck one that does not. */
const GOOD = {
  correct_chunk: { corrections: [{ id: "[s1]", text: "Hi." }] },
  identify_speakers: {
    speakers: [
      {
        segmentId: " s1",
        quote: "I am Ana",
        label: "Them 1",
        kind: "name",
        name: "Ana",
      },
    ],
  },
  summary_decisions: { decisions: [{ quote: "we go", text: "Go" }] },
  summary_action_items: {
    actionItems: [{ task: "Call", owner: "N/A", due: null }],
  },
  summary_action_timing: { timings: ["after the meeting"] },
  summary_key_points: { keyPoints: ["A", "B"] },
  summary_open_questions: { openQuestions: [] },
  summary_overview: { overview: "All good." },
  meeting_tags: { tags: ["garden"] },
  meeting_title: { title: "The garden" },
};
const wrong = (value) => {
  const copy = structuredClone(value);
  const field = Object.keys(copy)[0];
  const first = Array.isArray(copy[field]) ? copy[field][0] : undefined;
  switch (random(6)) {
    case 0:
      return {};
    case 1:
      return { [field]: 5 };
    case 2:
      return { ...copy, more: 1 };
    case 3:
      return [copy];
    case 4:
      if (first && typeof first === "object")
        delete first[pick(Object.keys(first))];
      return copy;
    default:
      if (first && typeof first === "object")
        first[pick(Object.keys(first))] = pick([null, 7, "other"]);
      return copy;
  }
};
const text = (name) => {
  const value = random(4) ? GOOD[name] : wrong(GOOD[name]);
  const json = JSON.stringify(value);
  return pick([
    ...Array(8).fill(json),
    `\`\`\`json\n${json}\n\`\`\``,
    json.slice(0, -2),
    "",
    " ",
    `<think>hm</think>${json}`,
  ]);
};
const usage = () => pick([0, 7, undefined]);
const served = (model) =>
  pick([
    model,
    model,
    model,
    model.toUpperCase(),
    `${model}-20260101`,
    `${model}-x`,
    `${model.replace("-latest", "")}-2603`,
    `${model.replace("-latest", "")}-20260301`,
    "",
    undefined,
  ]);
function reply(provider, model, name) {
  const said = text(name);
  const thought = some(15, () =>
    provider === "groq" ? "hm" : pick(["hm", " "]),
  );
  if (provider === "anthropic") {
    const block = pick(["text", "text", "text", "tool"]);
    const tool = { type: "tool_use", id: "t", name: "json" };
    let input;
    try {
      input = JSON.parse(said);
    } catch {
      input = {};
    }
    return {
      type: "message",
      id: "x",
      role: "assistant",
      model: served(model) ?? model,
      content: [
        ...(thought
          ? [{ type: "thinking", thinking: thought, signature: "s" }]
          : []),
        block === "text" ? { type: "text", text: said } : { ...tool, input },
      ],
      stop_reason: pick([
        ...Array(5).fill(block === "text" ? "end_turn" : "tool_use"),
        "end_turn",
        "max_tokens",
        "refusal",
        "stop_sequence",
        "pause_turn",
        null,
      ]),
      usage: {
        input_tokens: 5,
        output_tokens: 6,
        cache_read_input_tokens: usage(),
        cache_creation_input_tokens: usage(),
      },
    };
  }
  if (provider === "google")
    return {
      candidates: [
        {
          content: {
            role: "model",
            parts: [
              ...(thought ? [{ text: thought, thought: true }] : []),
              { text: said },
            ],
          },
          finishReason: pick([
            ...Array(6).fill("STOP"),
            "MAX_TOKENS",
            "SAFETY",
            "OTHER",
            "MALFORMED_FUNCTION_CALL",
            undefined,
          ]),
        },
      ],
      modelVersion: served(model),
      usageMetadata: some(80, () => ({
        promptTokenCount: 5,
        candidatesTokenCount: usage(),
        thoughtsTokenCount: usage(),
        cachedContentTokenCount: usage(),
      })),
    };
  const strict = provider === "mistral"; // its SDK wants these fields
  return {
    id: "x",
    object: "chat.completion",
    created: 1,
    model: served(model) ?? (strict ? model : undefined),
    choices: [
      {
        index: 0,
        message: {
          role: "assistant",
          content: said || pick(["", null]),
          ...(provider === "mistral" ? {} : { refusal: some(5, () => "no") }),
          [pick(["reasoning", "reasoning_content"])]: thought,
        },
        finish_reason: pick([
          ...Array(6).fill("stop"),
          "length",
          "content_filter",
          "tool_calls",
          "model_length",
          "eos",
          "",
          null,
        ]),
      },
    ],
    usage: some(strict ? 100 : 80, () => ({
      prompt_tokens: 5,
      completion_tokens: 6,
      total_tokens: 11,
      prompt_tokens_details: some(50, () => ({ cached_tokens: usage() })),
      completion_tokens_details: some(50, () => ({
        reasoning_tokens: usage(),
      })),
    })),
    timings: some(30, () => ({ predicted_n: 5 })),
  };
}
const REFUSALS = [
  "response_format is not supported",
  "invalid JSON Schema",
  "maximum context length",
  '"code": "context_length_exceeded", "prompt_tokens": 900, "context_tokens": 800',
  "no",
];
const refusal = () => ({
  status: pick([
    400, 400, 400, 401, 403, 404, 408, 409, 413, 418, 422, 429, 429, 500, 503,
  ]),
  headers: pick([
    {},
    { "retry-after": "2" },
    { "retry-after": "70" },
    { "retry-after-ms": "1500.5" },
    { "retry-after": "soon" },
    { "Retry-After": "0" },
  ]),
  body: pick([
    { error: { message: pick(REFUSALS), type: "x" } },
    { error: { message: pick(REFUSALS), type: "x" } },
    pick(REFUSALS),
  ]),
});
const numbers = () => ({
  temperature: some(40, () => pick([0, 0.7, 1.8])),
  top_p: some(30, () => 0.9),
  top_k: some(30, () => 40),
  max_tokens: some(40, () => pick([100, 4000, 32768])),
  thinking_budget: some(20, () => 64),
  reasoning_effort: some(20, () => "low"),
  stop: some(10, () => ["x"]),
  chat_template_kwargs: some(40, () =>
    pick([
      { enable_thinking: true },
      { reasoning_effort: "high" },
      { enable_thinking: false, preserve_thinking: true },
    ]),
  ),
});

const cases = [];
const count = Number(process.argv[3] ?? 6000);
while (cases.length < count) {
  const [provider, modelId] = pick(MODELS);
  const wire = short(provider, modelId);
  const step = pick(Object.keys(profiles.STEP_TASK));
  const taskId = profiles.STEP_TASK[step];
  getDb().exec("DELETE FROM settings");
  const link = some(50, () => ({
    [taskId]: { mode: "custom", params: numbers() },
  }));
  const settings = {
    llm_profile_links:
      link && JSON.stringify({ [`${provider}::${wire}`]: link }),
    meeting_enhance_timeout_seconds: some(20, () => "45"),
  };
  for (const [name, value] of Object.entries(settings))
    if (value) writeSetting(name, value);
  const entry = some(70, () => ({
    structured_output: pick([true, false, undefined]),
    reasoning: pick([true, false, undefined]),
    limit: some(80, () => ({
      context: pick([300, 4096, 200_000, 0]),
      output: pick([64, 8192, undefined, 10.5]),
    })),
    reasoning_options: pick([
      undefined,
      ["low", "medium"],
      ["none", "low"],
      { efforts: ["high", "minimal"] },
      { levels: [] },
    ]),
  }));
  registry[provider] = { models: entry ? { [wire]: entry } : {} };
  profiles.__clearModeCacheForTests();
  gateway.__clearLlamaCppCompletionForTests();
  const bounded = random(4) === 0;
  const budget = pick([512, 2048, 6000]);
  let profile = await profiles.resolveCallProfile({
    taskId,
    step,
    maxReasoningTokens: budget,
    pin: { provider, modelId },
    ...(bounded ? { reasoningSteps: { [step]: "bounded" } } : {}),
  });
  const resolved = structuredClone(profile);
  const off = bounded && random(3) === 0;
  if (off) profile = profiles.withReasoningOff(profile);
  if (random(6) === 0)
    profiles.rememberRejectedMode(profile, profile.structured);
  const stage = pick(STAGES);
  const limits = random(2) === 0;
  const schema = formatOf(step, stage, limits);
  const name = schema.name;
  const model =
    provider === "local-mlx-llm"
      ? `hf/${wire}`
      : provider === "server"
        ? wire.slice(2)
        : wire;
  answer = random(5)
    ? {
        status: 200,
        body: random(60)
          ? reply(provider, model, name)
          : pick([
              "no JSON",
              {},
              {
                id: "x",
                object: "chat.completion",
                created: 1,
                model,
                choices: [],
                usage: {
                  prompt_tokens: 1,
                  completion_tokens: 1,
                  total_tokens: 2,
                },
              },
            ]),
      }
    : random(8)
      ? refusal()
      : "down";
  const sent = structuredClone(answer);
  template = pick(["/apply-template", "/upstream"]);
  caught = [];
  let record;
  const messages = [
    { role: "user", content: pick(["Hi", "Word ".repeat(300)]) },
  ];
  const change = pick([
    undefined,
    undefined,
    undefined,
    undefined,
    "none",
    "add_validator_message",
    "llamacpp_completion",
  ]);
  const maxOutputTokens = pick([100, 900, 9000]);
  const mode = profiles.effectiveMode(profile);
  let outcome;
  try {
    const r = await gateway.callStructured({
      step,
      runId: "r",
      unitKey: "u",
      chunkIndex: null,
      schema,
      instructions: "Be brief.",
      messages,
      profile,
      maxOutputTokens,
      signal: new AbortController().signal,
      sink: {
        startAttempt() {},
        recordCall: (c) => {
          record = c;
          return { id: 1, attempt: 1 };
        },
      },
      ...(change
        ? { retry: { kind: "schema", change, validatorMessage: "x: bad" } }
        : {}),
    });
    outcome = { object: r.object };
  } catch (e) {
    if (!(e instanceof GatewayError)) throw e;
    outcome = {
      kind: e.kind,
      message: e.message,
      retry: e.retry && { change: e.retry.change, wait: e.retry.waitMs },
      runWide: e.runWide,
      where: e.where,
      cut: e.cutText,
      validator: e.validatorMessage,
      prompt_tokens: e.promptTokens,
      context_tokens: e.contextTokens,
    };
  }
  cases.push({
    provider,
    model: modelId,
    wire: model,
    step,
    settings,
    entry: entry ?? null,
    bounded,
    off,
    mode,
    budget,
    resolved,
    profile,
    stage,
    limits,
    template,
    messages,
    change,
    maxOutputTokens,
    caught,
    answer: sent,
    outcome,
    after: profiles.effectiveMode(profile),
    record: record && {
      instructions: record.instructions,
      messages: record.messages,
      schema: [
        record.schema.name,
        record.schema.version,
        JSON.stringify(record.schema.json),
      ],
      params: record.params,
      rawText: record.rawText,
      parsed: record.parsed,
      thoughts: record.reasoningChars,
      finish: record.finishUnified,
      finishRaw: record.finishRaw,
      usage: { cacheWrite: null, ...record.usage },
      served: record.modelServed,
      requested: record.modelRequested,
      retryReason: record.retryReason,
      error: [record.errorKind, record.errorDetail],
    },
  });
}
process.stdout.write(`\u001e${JSON.stringify(cases)}`);
