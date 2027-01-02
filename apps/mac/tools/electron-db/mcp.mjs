// The MCP server of the Electron app.
//
//   node mcp.mjs list   prints what `tools/list` gives
//   node mcp.mjs call   one JSON line `[tool, args]` gives one line: what `tools/call` gives
//
// Each answer starts with U+001E: the server writes its log to the same place.
import { randomUUID } from "node:crypto";
import { createInterface } from "node:readline";
import { repo } from "./source.mjs";

process.env.OPENSTYLE_MCP_TOKEN = randomUUID();
const { default: createApp } = await import(
  `${repo}/apps/server/src/index.ts`
);
const app = createApp();
const ask = async (method, params = {}) => {
  const answer = await app.request("http://127.0.0.1/mcp", {
    method: "POST",
    headers: {
      authorization: `Bearer ${process.env.OPENSTYLE_MCP_TOKEN}`,
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
      "x-openstyle-agent": "parity/1",
      host: "127.0.0.1",
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const { result, error } = await answer.json();
  return error ? { error } : result;
};
const say = (answer) =>
  new Promise((done) =>
    process.stdout.write(`\u001e${JSON.stringify(answer)}\n`, done),
  );
if (process.argv[2] === "list") await say((await ask("tools/list")).tools);
else
  for await (const line of createInterface({ input: process.stdin })) {
    const [name, args] = JSON.parse(line);
    await say(await ask("tools/call", { name, arguments: args }));
  }
process.exit();
