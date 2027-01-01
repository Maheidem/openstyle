// The recorder of the Electron app writes the runs of the language models into a database, for the tests
// of openstyle-db. One JSON line `[method, ...values]` for each call, and one answer for each: it starts
// with U+001E, because the server also writes its log to the output.
//
//   node runs.mjs <database> < calls

import { createInterface } from "node:readline";
import { DatabaseSync } from "node:sqlite";
import { server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
const { createLlmRecorder, createRunAdmin } = await server("llm/recorder.ts");
const db = new DatabaseSync(process.argv[2]);
db.exec("PRAGMA foreign_keys = ON");
const all = { ...createRunAdmin(db), ...createLlmRecorder(db) };

for await (const line of createInterface({ input: process.stdin })) {
  const [method, ...values] = JSON.parse(line);
  const answer = all[method](...values.map((v) => v ?? undefined));
  process.stdout.write(`\u001e${JSON.stringify(answer ?? null)}\n`);
}
