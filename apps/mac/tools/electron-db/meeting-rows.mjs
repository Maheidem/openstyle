// The routes of the Electron app write the rows of meetings into a database, for the tests of
// openstyle-db. One JSON line `[method, path, body]` for each request, and one answer for each:
// the status and the JSON. A path "import" sends the form fields of the body and a sound of a second.
// "fakes" sets the output of the diarizer for the next jobs, and "wait" waits for the end of a job.
// "sql" changes the rows, and "scan" looks for the voices in older meetings.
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
const { __setMeetingsTestOverrides } = await import(
  `${repo}/apps/server/src/routes/meetings.ts`
);
const imports = await route("meetings-import");
const records = await route("meetings-runs");
const lib = (name) => import(`${repo}/apps/server/src/lib/${name}.ts`);
const { getDb } = await lib("db");
const scan = await lib("meetings/library-scan");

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

const SENTENCES = [
  "Yes.",
  "We look at the garden.",
  "The trees can wait.",
  "Tom brings the new plan for the next week.",
  "I agree with the second part.",
];

/** Words at equal distances, as `words_of` of tests/fake-providers. */
function wordsOf(text, n) {
  const words = text.split(" ");
  const ms = Math.floor(n / 16);
  const at = (i) => Math.floor((i * ms) / words.length) / 1000;
  return words.map((w, i) => ({
    text: w.replace(/\.+$/, ""),
    start: at(i),
    end: at(i + 1),
  }));
}

/** The same rule as the model `sizes` of tests/fake-providers. */
async function transcribe({ audio, wordTimestamps }) {
  const n = Math.floor(audio.length / 2);
  if (n % 7 === 0) throw new Error("no");
  if (n % 5 === 0) return { text: "" };
  if (n % 11 === 0) return { text: "Openstyle Friday" };
  const more = Array.from(
    { length: Math.floor(n / 32000) },
    (_, i) => SENTENCES[(n + i) % 5],
  );
  const text = [`Part ${n} of the talk about the garden.`, ...more].join(" ");
  return wordTimestamps && n % 3 !== 0
    ? { text, words: wordsOf(text, n) }
    : { text };
}

/** The same rule as the false aligner. */
async function alignChunk(audio, text, language) {
  const n = Math.floor(audio.length / 2);
  if (language !== "Portuguese" || n % 3 === 0) throw new Error("no");
  return n % 13 === 0 ? [] : wordsOf(text, n);
}

let diarizer;
/** `voices` and `vad`: what the helper prints. Null: it fails. */
function fakes({ voices, vad, model, language, provider, aligner }) {
  const helper = {
    resolveBinaryPath: () => "helper",
    resolveModelsDirPath: () => "models",
    execFile: async (_file, [first]) => {
      const stdout =
        first === "--probe" ? "READY" : first === "--vad" ? vad : voices;
      if (stdout === null) throw new Error("no");
      return { stdout, stderr: "" };
    },
  };
  diarizer = helper;
  __setMeetingsTestOverrides({
    alignerReady: aligner === true,
    appleSilicon: true,
    canRunMlx: true,
    alignChunk,
    startAlignerDownload: () => false,
    diarizeDeps: helper,
    vadDeps: helper,
    createTranscriberDeps: async (extras) => ({
      ...extras,
      backoffBaseMs: 1,
      getProvider: () => ({ transcribe }),
      resolveConfig: () => ({
        providerId: provider ?? "server",
        modelId: model,
        apiKey: "k",
        bias: null,
        ...(language ? { language } : {}),
      }),
    }),
  });
}

/** The ids of the answers: `$3$` in a request is the id in the answer to request 3. */
const ids = [];

for await (const line of createInterface({ input: process.stdin })) {
  const known = line.replace(/\$(\d+)\$/g, (_, n) => ids[n] ?? "none");
  const [method, path, body] = JSON.parse(known);
  let answer;
  if (path === "fakes") {
    fakes(body);
    answer = new Response("{}");
  } else if (path === "sql") {
    getDb().exec(body);
    answer = new Response("{}");
  } else if (path === "scan") {
    scan.startLibraryScan(diarizer);
    while (scan.getLibraryScanStatus().status === "running")
      await new Promise((done) => setTimeout(done, 10));
    answer = new Response(JSON.stringify(scan.getLibraryScanStatus()));
  } else if (path.startsWith("wait/")) {
    for (;;) {
      answer = await meetings.request(path.slice(4));
      if ((await answer.clone().json()).job === null) break;
      await new Promise((done) => setTimeout(done, 10));
    }
  } else if (path === "import") {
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
  } else if (/\/llm-(runs|calls)/.test(path)) {
    answer = await records.request(path);
  } else {
    answer = await meetings.request(path, {
      method,
      headers: { "content-type": "application/json" },
      body: body && JSON.stringify(body),
    });
  }
  const text = await answer.text();
  const json = text.startsWith("{") ? JSON.parse(text) : text;
  ids.push(json.id);
  process.stdout.write(`${JSON.stringify([answer.status, json])}\n`);
}
// A long answer is still on its way.
process.stdout.write("", () => process.exit());
