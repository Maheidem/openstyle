// The sampling values of the Electron app for one call, for random settings of a person.
import { server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
const { getDb, writeSetting } = await server("db.ts");
getDb().exec(
  "INSERT INTO own_servers (id, base_url, server_key) VALUES ('s', 'http://127.0.0.1:9', 'k')",
);
const { resolveTaskCall } = await server("llm/task-profiles.ts");

let seed = 11;
const random = (n) => {
  seed = (seed * 48271) % 2147483647;
  return seed % n;
};
const pick = (list) => list[random(list.length)];
const some = (chance, value) => (random(100) < chance ? value : undefined);

const VALUES = {
  temperature: [0, 0.3, 1, 2, 2.5, -1, "1", null, 0.7],
  top_p: [0, 0.9, 1, 1.5, "x"],
  top_k: [40, 0, 500, 501, 3.5],
  min_p: [0, 0.1, 0.6],
  repetition_penalty: [1, 1.1, 0.9],
  presence_penalty: [-2, 1.5, 3],
  max_tokens: [1, 100, 4000, 32768, 40000, 12.5, "9"],
  thinking_budget: [0, 512, 99999],
  reasoning_effort: ["low", "", "x".repeat(33)],
  chat_template_kwargs: [
    { enable_thinking: true },
    { reasoning_effort: "high" },
    { preserve_thinking: true, other: 1 },
    { enable_thinking: "yes" },
    {},
    [1, 2],
    "x",
    null,
  ],
  model: ["other"],
  messages: [[]],
  stream: [true],
  tools: [[]],
  tool_choice: ["none"],
  n: [2],
  stop: [["x"]],
  response_format: [{ type: "text" }],
  grammar: ["x"],
  anything: [{ a: [1] }],
};
// Most values are good ones, or the whole setting would not count nearly always.
const params = () =>
  Object.fromEntries(
    Object.entries(VALUES)
      .filter(() => random(4) === 0)
      .map(([key, all]) => [
        key,
        random(12) ? pick(all.slice(0, 2)) : pick(all),
      ]),
  );
const PRESETS = ["user_a", "user_b", "builtin:qwen-fast", "builtin:gone"];
const { BUILTIN_LLM_PRESETS } = await import("@openstyle/validations");
PRESETS.push(...BUILTIN_LLM_PRESETS.map((p) => p.id));
const MODELS = [
  ["local-mlx-llm", "local-mlx-llm/gemma-4-e2b-qat-4bit"],
  ["local-mlx-llm", "gemma-4-e4b-qat-4bit"],
  ["local-mlx-llm", "local-mlx-llm/qwen3.8-27b-4bit"],
  ["server", "server/s/some-model"],
  ["server", "server/s/Qwen3.8-27B-8bit"],
  ["openai", "openai/gpt-4o-mini"],
  ["google", "gemini-2.5-flash"],
  ["anthropic", "anthropic/claude-haiku-4-5"],
];
const key = ([provider, id]) =>
  `${provider}::${id.startsWith(`${provider}/`) ? id.slice(provider.length + 1) : id}`;
const link = (other) => ({
  mode: pick(["preset", "preset", "custom", "custom", "auto", "wrong"]),
  presetId: some(75, pick([...PRESETS, "", "x".repeat(81)])),
  params: some(70, random(12) ? params() : pick([[1], "x", null])),
  ...(other && {
    modelOverride: some(35, {
      provider: "local-mlx-llm",
      model_id: pick(MODELS)[1],
    }),
  }),
});
const preset = (id) => ({
  id: random(25) ? id : pick(["bad", ""]),
  name: random(25)
    ? pick(["My Qwen", "fast E2B", "Nemotron x", "plain", "26B e4b"])
    : pick(["", "n".repeat(61)]),
  params: random(30) ? params() : pick([[1], null]),
  createdAt: "2026-01-01",
  updatedAt: random(30) ? "2026-01-01" : undefined,
});
const text = (value) =>
  random(25) ? JSON.stringify(value) : pick(["", "{", "[]", "null", "5"]);

const TASKS = ["cleanup", "meetingEnhance", "meetingSummarize", "meetingChat"];
const tasks = (make) => ({
  ...Object.fromEntries(TASKS.map((task) => [task, make()])),
  other: 1,
});

const cases = [];
for (let i = 0; i < 20000; i++) {
  const model = pick(MODELS);
  const settings = {
    llm_parameter_presets: some(70, () =>
      text({ presets: [preset("user_a"), preset("user_b")] }),
    ),
    llm_profile_links: some(60, () =>
      text({
        [key(random(4) ? model : pick(MODELS))]: tasks(() => link(false)),
      }),
    ),
    llm_profile_links_migrated: some(50, () => "1"),
    llm_task_assignments: some(50, () => text(tasks(() => link(true)))),
    cleanup_sampling: some(50, () => text(params())),
  };
  getDb().exec("DELETE FROM settings");
  for (const name of Object.keys(settings)) {
    settings[name] = settings[name]?.() ?? null;
    if (settings[name] !== null) writeSetting(name, settings[name]);
  }
  const budget = pick([64, 512, 4096]);
  const [provider, modelId] = model;
  const task = pick(TASKS);
  const call = await resolveTaskCall(task, {
    autoMaxOutputTokens: budget,
    pin: { provider, modelId },
  });
  cases.push({
    provider,
    task,
    model: modelId,
    settings,
    budget,
    temperature: call.temperature,
    top_p: call.topP ?? null,
    max: call.maxOutputTokens,
    params: call.samplingParams,
    source: call.source,
    dropped: call.droppedKeys,
    own: call.presetKeys.topLevel,
    own_template: call.presetKeys.chatTemplateKwargs,
  });
}
process.stdout.write(JSON.stringify(cases));
