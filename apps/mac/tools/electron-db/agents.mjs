// The installer of the Electron app for the AI apps, on the commands of a folder. It never finds a real one.
//
//   node agents.mjs <folder with the commands> <home> <program> [<argument>...]
//
// One line `["list"]`, `["add", tool]` or `["remove", tool]` gives one line: the rows or the row.
import { createInterface } from "node:readline";
import { main } from "./source.mjs";

const [bin, home, launcher, ...args] = process.argv.slice(2);
globalThis.__dirname = import.meta.dirname; // the bundle of the Electron app has it
const { AgentInstaller } = await main("agent-install.ts");
const installer = new AgentInstaller({
  registration: { name: "openstyle", launcher, args },
  env: {
    ...process.env,
    OPENSTYLE_E2E: "1",
    OPENSTYLE_E2E_AGENT_BIN: bin,
    PI_CODING_AGENT_DIR: `${home}/pi`,
  },
  home,
});
for await (const line of createInterface({ input: process.stdin })) {
  const [what, tool] = JSON.parse(line);
  const answer =
    what === "list" ? await installer.rescan() : await installer[what](tool);
  process.stdout.write(`\u001e${JSON.stringify(answer)}\n`);
}
process.exit();
