// A conversation of the Electron app with a language model, with a network that is not real: for each case its
// requests and what it makes of the streamed answers. openstyle-providers/tests/talk.rs does the same and compares.
//
// One JSON line for each case, after the name of the rule: `provider`, `model`, `temperature`, `topP`, `sampling`, `system`, `messages`, `tools`,
// `steps`, and `answers`: a list of `[status, text]`.

import { registerHooks } from "node:module";
import { createInterface } from "node:readline";
import { server } from "./source.mjs";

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
const { getDb } = await server("db.ts");
getDb().exec(`
  INSERT INTO api_keys (provider, key) VALUES ('openai', 'k-openai'), ('groq', 'k-groq'), ('openrouter', 'k-router'), ('vercel', 'k-vercel'), ('anthropic', 'k-anthropic'), ('google', 'k-google'), ('mistral', 'k-mistral');
  INSERT INTO own_servers (id, base_url, api_key, server_key) VALUES ('s', 'http://127.0.0.1:9', 'k-own', 'a');
`);
const { createChatModel } = await server("providers.ts");
const { createAskTools } = await server("chat/chat-tools.ts");
const { stepCountIs, streamText } = await import(
  new URL("../../../server/node_modules/ai/dist/index.js", import.meta.url)
);

let answers;
let caught;
globalThis.fetch = async (url, init) => {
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
  const [status, text] = answers.shift() ?? [500, "no more answers"];
  return new Response(text, {
    status,
    headers: {
      "content-type": status === 200 ? "text/event-stream" : "application/json",
    },
  });
};

for await (const line of createInterface({ input: process.stdin })) {
  const [, c] = JSON.parse(line);
  caught = [];
  answers = c.answers;
  const tools = createAskTools({
    scope: { kind: "all", id: null },
    sources: null,
    steps: [],
    actionRegistry: c.tools === "change" ? {} : null,
    collectedProposals: [],
  });
  const calls = [];
  for (const [name, tool] of Object.entries(tools))
    tool.execute = async (input) => {
      calls.push([name, input]);
      return `Result of ${name}`;
    };
  const result = streamText({
    model: await createChatModel(c.provider, c.model, {
      task: "meetingChat",
      sampling: c.sampling,
    }),
    system: c.system,
    messages: c.messages.map(([role, content]) => ({ role, content })),
    temperature: c.temperature,
    ...(c.topP !== null ? { topP: c.topP } : {}),
    maxOutputTokens: c.most,
    maxRetries: 0,
    onError: () => {},
    ...(c.tools ? { tools, stopWhen: stepCountIs(c.steps) } : {}),
  });
  let text = "";
  let error = null;
  let end = null;
  for await (const part of result.fullStream) {
    if (part.type === "text-delta") text += part.text;
    else if (part.type === "error")
      error = `${part.error?.message ?? part.error}`;
    else if (part.type === "finish")
      end = [
        part.finishReason,
        part.totalUsage.inputTokens ?? null,
        part.totalUsage.outputTokens ?? null,
        part.totalUsage.inputTokenDetails?.cacheReadTokens ?? null,
      ];
  }
  process.stdout.write(
    `\u001e${JSON.stringify({ requests: caught, text, calls, error, end })}\n`,
  );
}
process.stdout.write("", () => process.exit());
