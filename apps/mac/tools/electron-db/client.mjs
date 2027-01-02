// The official client of MCP on our program, as an agent uses it.
//
//   node client.mjs <program> <data folder>   prints one JSON line with what it got
import { createRequire } from "node:module";
import { repo } from "./source.mjs";

// The Electron app has the package.
const load = createRequire(`${repo}/apps/electron/package.json`);
const { Client } = load("@modelcontextprotocol/client");
const { StdioClientTransport } = load("@modelcontextprotocol/client/stdio");

const [command, folder] = process.argv.slice(2);
const client = new Client({ name: "real-client", version: "1" });
await client.connect(
  new StdioClientTransport({ command, args: ["--user-data", folder] }),
);
const { tools } = await client.listTools();
const call = (name, args = {}) => client.callTool({ name, arguments: args });
const made = await call("create_folder", { name: "From a client" });
const list = await call("list_folders");
const wrong = await call("get_meeting", { meeting_id: "nope" });
console.log(
  JSON.stringify({
    server: client.getServerVersion().name,
    tools: tools.length,
    made,
    list,
    wrong,
  }),
);
await client.close();
