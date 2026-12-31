// The HTTP requests of the Electron app for one dictation, caught before they leave the process.
// openstyle-providers/tests/wire.rs sends its own and compares.
import { server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
const { getDb, writeSetting } = await server("db.ts");
getDb().exec(`
  INSERT INTO api_keys (provider, key) VALUES ('openai', 'k-openai'), ('groq', 'k-groq'), ('openrouter', 'k-router'), ('vercel', 'k-vercel'), ('anthropic', 'k-anthropic'), ('google', 'k-google'), ('mistral', 'k-mistral');
  INSERT INTO own_servers (id, base_url, api_key, server_key) VALUES
    ('srv_1', 'http://127.0.0.1:9/', 'k-own', 'a'), ('srv_2', 'http://127.0.0.1:9/v1', NULL, 'b');
`);
let caught;
globalThis.fetch = async (url, init) => {
  const headers = new Headers(init.headers);
  const body =
    init.body instanceof FormData
      ? await Promise.all(
          [...init.body].map(async ([name, v]) => [
            name,
            typeof v === "string"
              ? v
              : { file: v.name, type: v.type, bytes: v.size },
          ]),
        ).then((fields) => fields.sort(([a], [b]) => a.localeCompare(b)))
      : typeof init.body === "string"
        ? JSON.parse(init.body)
        : { type: headers.get("content-type"), bytes: init.body.length };
  const key = ["authorization", "x-api-key", "x-goog-api-key", "xi-api-key"]
    .map((name) => headers.get(name))
    .find(Boolean);
  const version = headers.get("anthropic-version") ?? undefined;
  caught = { url: `${url}`, key: key ?? null, version, body };
  return Response.json({
    text: "ok",
    x_groq: { id: "x" },
    language: "english",
    id: "x",
    object: "chat.completion",
    created: 1,
    model: "m",
    choices: [
      {
        index: 0,
        message: { role: "assistant", content: "ok" },
        finish_reason: "stop",
      },
    ],
    usage: {
      prompt_tokens: 1,
      completion_tokens: 1,
      total_tokens: 2,
      input_tokens: 1,
      output_tokens: 1,
    },
    // ElevenLabs.
    language_code: "eng",
    language_probability: 1,
    words: [],
    results: { channels: [{ alternatives: [{ transcript: "ok" }] }] },
    // Anthropic and Google.
    type: "message",
    role: "assistant",
    content: [{ type: "text", text: "ok" }],
    stop_reason: "end_turn",
    candidates: [
      { content: { parts: [{ text: "ok" }] }, finishReason: "STOP" },
    ],
  });
};

// One by one: node cannot load the registry, which also has the Core ML provider.
const speech = {
  openai: "OpenAITranscriptionProvider",
  groq: "GroqTranscriptionProvider",
  server: "ServerTranscriptionProvider",
  deepgram: "DeepgramTranscriptionProvider",
  elevenlabs: "ElevenLabsTranscriptionProvider",
};
const getProvider = async (id) => {
  const module = await server(`streaming/providers/${id}.ts`);
  return new module[speech[id]]();
};
const { resolveTaskCall } = await server("llm/task-profiles.ts");
const { getLlmProvider } = await server("llm/registry.ts");
const { createChatModel } = await server("providers.ts");
const { postProcess } = await import("@openstyle/stt");

const { buildAsrVocabularyBias } = await server("vocabulary-bias.ts");

const out = { speech: [], files: [], cleanup: [] };
const audio = new Uint8Array(100);
audio.set(new TextEncoder().encode("RIFF....WAVEfmt "));
for (const [provider, model, apiKey] of [
  ["openai", "openai/whisper-1", "k-openai"],
  ["openai", "gpt-4o-transcribe", "k-openai"],
  ["openai", "gpt-transcribe", "k-openai"],
  ["openai", "openai/gpt-live-transcribe", "k-openai"],
  ["groq", "groq/whisper-large-v3-turbo", "k-groq"],
  ["server", "server/srv_1/org/model", "local"],
  ["server", "server/srv_2/model", "local"],
])
  for (const language of [undefined, "pt"])
    for (const prompt of [undefined, "Terms: Ana."]) {
      const bias = prompt && { kind: "prompt", text: prompt };
      const result = await (await getProvider(provider)).transcribe({
        audio,
        model,
        apiKey,
        language,
        bias,
      });
      out.speech.push({ provider, model, language, prompt, result, ...caught });
    }
for (const [provider, model] of [
  ["deepgram", "deepgram/nova-3"],
  ["deepgram", "nova-2-general"],
  ["elevenlabs", "elevenlabs/scribe_v2"],
  ["elevenlabs", "scribe_v2_realtime"],
  ["elevenlabs", "scribe_v1"],
])
  for (const language of [undefined, "pt"])
    for (const terms of [[], ["Ana Lima", "a b", "x".repeat(60)]]) {
      await (await getProvider(provider)).transcribe({
        audio,
        model,
        apiKey: `k-${provider}`,
        language,
        bias: buildAsrVocabularyBias(provider, model, terms),
      });
      out.files.push({ provider, model, language, terms, ...caught });
    }
const own = JSON.stringify({
  temperature: 0.7,
  top_p: 0.9,
  top_k: 40,
  max_tokens: 4000,
});
const most = JSON.stringify({ temperature: 1.8, max_tokens: 32768 });
const claude =
  "sonnet-5-5 opus-5-5 haiku-5-5 opus-5 fable-5-2 fable-5 opus-4-8 opus-4-7 sonnet-5.5 opus-4-6 sonnet-4-6 haiku-4-5 opus-4-1 sonnet-4-20250514 opus-4-20250514 3-haiku-20240307 3-7-sonnet-latest instant-1.2 next".split(
    " ",
  );
for (const [provider, model, sampling] of [
  ["openai", "openai/gpt-4o-mini"],
  ["openai", "gpt-5-mini"],
  ["openai", "gpt-5.1"],
  ["openai", "gpt-6-luna"],
  ["openai", "gpt-5-chat-latest"],
  ["openai", "o4-mini"],
  ["groq", "groq/qwen/qwen3-32b"],
  ["groq", "openai/gpt-oss-20b"],
  ["groq", "llama-3.3-70b-versatile"],
  ["openrouter", "openrouter/openai/gpt-5-mini"],
  ["vercel", "anthropic/claude-sonnet-5.5"],
  ["server", "server/srv_1/org/model"],
  ["server", "server/srv_2/Qwen4-35B-A3B-4bit"],
  ["server", "server/srv_2/gpt-5-mini"],
  ["openai", "openai/gpt-4o-mini", own],
  ["openai", "gpt-5-mini", own],
  ["groq", "llama-3.3-70b-versatile", own],
  ["openrouter", "openrouter/openai/gpt-5-mini", own],
  ["server", "server/srv_1/org/model", own],
  ["server", "server/srv_2/gpt-5-mini", own],
  ...[undefined, own, most].flatMap((sampling) => [
    ...claude.map((name) => ["anthropic", `claude-${name}`, sampling]),
    ["google", "google/gemini-2.5-flash", sampling],
    ["google", "gemini-3-flash-preview", sampling],
    ["google", "gemini-3.5-flash-lite", sampling],
    ["google", "gemini-3.10-pro", sampling],
    ["google", "gemini-4-flash", sampling],
    ["google", "gemma-3-27b-it", sampling],
    ["mistral", "mistral/mistral-small-latest", sampling],
    ["mistral", "magistral-small-latest", sampling],
  ]),
]) {
  getDb().exec("DELETE FROM settings");
  if (sampling) writeSetting("cleanup_sampling", sampling);
  const call = await resolveTaskCall("cleanup", {
    autoMaxOutputTokens: 512,
    pin: { provider, modelId: model },
  });
  await postProcess({
    model: await createChatModel(provider, model, {
      task: "cleanup",
      sampling: call.samplingParams,
    }),
    text: "hi",
    system: "SYSTEM",
    prompt: "USER",
    temperature: call.temperature,
    topP: call.topP,
    maxOutputTokens: call.maxOutputTokens,
    providerOptions: getLlmProvider(provider)?.providerOptions?.(
      model,
      call.reasoningEnabled,
    ),
    onError: (e) => {
      throw e;
    },
  });
  out.cleanup.push({ provider, model, sampling, ...caught });
}
console.log(JSON.stringify(out));
