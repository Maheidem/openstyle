// The routes of the Electron app write the rows of meetings into a database, for the tests of
// openstyle-db. One JSON line `[method, path, body]` for each request, and one answer for each:
// the status and the JSON. A path "import" sends the form fields of the body and a sound of a second.
//
//   node meeting-rows.mjs <database> < requests
import { readFileSync } from "node:fs";
import { createRequire, registerHooks } from "node:module";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { repo } from "./source.mjs";

// Node alone cannot remove all TypeScript of the routes.
const typescript = createRequire(`${repo}/apps/server/package.json`)(
  "typescript",
);
registerHooks({
  load(url, context, next) {
    if (!url.endsWith(".ts")) return next(url, context);
    const { outputText } = typescript.transpileModule(
      readFileSync(fileURLToPath(url), "utf8"),
      { compilerOptions: { module: "esnext", target: "esnext" } },
    );
    return { format: "module", source: outputText, shortCircuit: true };
  },
});

process.env.OPENSTYLE_DB_PATH = process.argv[2];
globalThis.__dirname = repo;
const route = async (name) =>
  (await import(`${repo}/apps/server/src/routes/${name}.ts`)).default;
const meetings = await route("meetings");
const imports = await route("meetings-import");

function sound() {
  const wav = Buffer.alloc(44 + 32_000);
  wav.write("RIFF");
  wav.writeUInt32LE(36 + 32_000, 4);
  wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(16_000, 24);
  wav.writeUInt32LE(32_000, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write("data", 36);
  wav.writeUInt32LE(32_000, 40);
  return wav;
}

for await (const line of createInterface({ input: process.stdin })) {
  const [method, path, body] = JSON.parse(line);
  let answer;
  if (path === "import") {
    const form = new FormData();
    const { file, ...fields } = body;
    for (const [name, value] of Object.entries(fields)) form.set(name, value);
    form.set("audio", new Blob([sound()]), file);
    // The form needs its length and boundary in the header.
    const request = new Request("http://x/import", {
      method: "POST",
      body: form,
    });
    answer = await imports.request(request);
  } else {
    answer = await meetings.request(path, {
      method,
      headers: { "content-type": "application/json" },
      body: body && JSON.stringify(body),
    });
  }
  const text = await answer.text();
  const json = text.startsWith("{") ? JSON.parse(text) : text;
  process.stdout.write(`${JSON.stringify([answer.status, json])}\n`);
}
process.exit();
