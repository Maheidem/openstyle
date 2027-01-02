// The MCP server of the Electron app.
//
//   node mcp.mjs list   prints what `tools/list` gives
import { randomUUID } from "node:crypto";
import { repo } from "./source.mjs";

process.env.OPENSTYLE_MCP_TOKEN = randomUUID();
const { createMcpRoute } = await import(
  `${repo}/apps/server/src/mcp/index.ts`
);

const route = createMcpRoute(() => new Response("{}"));
const ask = async (method, params = {}) => {
  const answer = await route.request("/", {
    method: "POST",
    headers: {
      authorization: `Bearer ${process.env.OPENSTYLE_MCP_TOKEN}`,
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
      host: "127.0.0.1",
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  return (await answer.json()).result;
};
if (process.argv[2] === "list") {
  const { tools } = await ask("tools/list");
  // The server writes its log to the same place.
  process.stdout.write(`\u001e${JSON.stringify(tools)}\n`, () =>
    process.exit(),
  );
}
