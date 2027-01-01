#!/usr/bin/env node

// The Rust core of the native Mac app against the Electron server, on the
// databases of two kept runs of `pnpm meeting:eval` (the same meetings, models
// and flags). See "The native Mac app" in .claude/skills/meeting-eval/SKILL.md.
//
// Prints and writes numbers, short meeting ids and step names only. Never text.
//
// Usage: native-parity.mjs <out dir of Electron> <out dir of Rust> [--out <json>]

import { existsSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { DatabaseSync } from "node:sqlite";

const [a, b] = process.argv.slice(2);
const outAt = process.argv.indexOf("--out");
if (!a || !b) {
  console.error("usage: native-parity.mjs <electron out> <rust out> [--out f]");
  process.exit(2);
}

const words = (text) =>
  (text ?? "").toLowerCase().match(/[\p{L}\p{N}']+/gu) ?? [];

/** The smallest number of changed, added and lost words. */
function distance(x, y) {
  let row = Uint32Array.from({ length: y.length + 1 }, (_, i) => i);
  for (let i = 1; i <= x.length; i += 1) {
    const next = new Uint32Array(y.length + 1);
    next[0] = i;
    for (let j = 1; j <= y.length; j += 1)
      next[j] = Math.min(
        row[j] + 1,
        next[j - 1] + 1,
        row[j - 1] + (x[i - 1] === y[j - 1] ? 0 : 1),
      );
    row = next;
  }
  return row[y.length];
}

const open = (file) => new DatabaseSync(file, { readOnly: true });
const all = (db, sql, ...args) => db.prepare(sql).all(...args);

/** How many keys both sides have, and how many of them have equal values. */
function pairs(rowsA, rowsB, key, value) {
  const left = new Map(rowsA.map((r) => [key(r), value(r)]));
  const right = new Map(rowsB.map((r) => [key(r), value(r)]));
  const both = [...left.keys()].filter((k) => right.has(k));
  const differ = both.filter((k) => left.get(k) !== right.get(k));
  return {
    electron: left.size,
    rust: right.size,
    both: both.length,
    equal: both.length - differ.length,
    differ,
  };
}

function transcript(x, y, id) {
  const sql =
    "SELECT source, idx, start_ms, end_ms, text, status, speaker_label FROM meeting_segments WHERE meeting_id = ? ORDER BY start_ms, source, idx";
  const [l, r] = [all(x, sql, id), all(y, sql, id)];
  const text = (rows, source) =>
    rows.filter((s) => s.source === source).flatMap((s) => words(s.text));
  const sides = ["mic", "system"].map((s) => [text(l, s), text(r, s)]);
  const count = sides.reduce((n, [t]) => n + t.length, 0);
  const wrong = sides.reduce((n, [t, u]) => n + distance(t, u), 0);
  const key = (s) => `${s.source}:${s.start_ms}:${s.end_ms}`;
  const turn = "SELECT * FROM meeting_diarizer_turns WHERE meeting_id = ?";
  return {
    spans: pairs(l, r, key, (s) => s.text),
    speakers: pairs(l, r, key, (s) => s.speaker_label),
    turns: pairs(
      all(x, turn, id),
      all(y, turn, id),
      (t) => JSON.stringify(t),
      () => 1,
    ),
    words: count,
    wordsRust: sides.reduce((n, [, u]) => n + u.length, 0),
    wordsDiffer: wrong,
    wordErrorRate: count ? Number((wrong / count).toFixed(5)) : 0,
    failed: [l, r].map(
      (rows) => rows.filter((s) => s.status === "failed").length,
    ),
  };
}

function notes(x, y, id) {
  const calls =
    "SELECT r.kind, c.step_key, c.attempt, c.messages_json, c.schema_json, c.params_json, c.raw_text, c.error_kind FROM llm_calls c JOIN llm_runs r ON r.id = c.run_id WHERE r.meeting_id = ?";
  const [l, r] = [all(x, calls, id), all(y, calls, id)];
  const key = (c) => `${c.kind} ${c.step_key} ${c.attempt}`;
  const one = (sql) =>
    pairs(
      all(x, sql, id),
      all(y, sql, id),
      (s) => s.k,
      (s) => s.v,
    );
  return {
    prompts: pairs(l, r, key, (c) => c.messages_json + c.schema_json),
    params: pairs(l, r, key, (c) => c.params_json),
    answers: pairs(l, r, key, (c) => `${c.raw_text} ${c.error_kind}`),
    texts: one(
      "SELECT id AS k, enhanced_text AS v FROM meeting_segments WHERE meeting_id = ?",
    ),
    names: one(
      "SELECT speaker_label AS k, suggested_name || suggested_kind AS v FROM meeting_speakers WHERE meeting_id = ?",
    ),
    summary: one(
      "SELECT 1 AS k, summary_json AS v FROM meeting_summaries WHERE meeting_id = ?",
    ),
    tags: one(
      "SELECT t.name AS k, 1 AS v FROM meeting_tags m JOIN tags t ON t.id = m.tag_id WHERE m.meeting_id = ?",
    ),
    runs: [x, y].map((db) =>
      all(db, "SELECT kind, status FROM llm_runs WHERE meeting_id = ?", id)
        .map((s) => `${s.kind} ${s.status}`)
        .join(", "),
    ),
  };
}

const result = {};
for (const model of readdirSync(join(a, "runs")))
  for (const id8 of readdirSync(join(a, "runs", model))) {
    const files = [a, b].map((d) => join(d, "runs", model, id8, "test.db"));
    if (!files.every(existsSync)) {
      console.error(`${model} ${id8}: a run is missing`);
      process.exitCode = 1;
      continue;
    }
    const [x, y] = files.map(open);
    const { id } = x
      .prepare("SELECT id FROM meetings WHERE id LIKE ?")
      .get(`${id8}%`);
    const found = { transcript: transcript(x, y, id), notes: notes(x, y, id) };
    result[`${model} ${id8}`] = found;
    console.log(`${model} ${id8}`);
    for (const [part, rows] of Object.entries({
      ...found.transcript,
      ...found.notes,
    }))
      console.log(
        rows?.differ
          ? `  ${part}: ${rows.equal} of ${rows.both} equal (Electron ${rows.electron}, Rust ${rows.rust})${rows.differ.length && part !== "turns" && rows.differ.length < 9 && ["prompts", "params", "answers"].includes(part) ? ` differ: ${rows.differ.join("; ")}` : ""}`
          : `  ${part}: ${Array.isArray(rows) ? rows.join(" | ") : rows}`,
      );
    x.close();
    y.close();
  }
if (outAt > 0) {
  // The keys of tags and names hold words of the person: only counts go out.
  const clean = JSON.stringify(
    result,
    (key, value) => (key === "differ" ? value.length : value),
    1,
  );
  writeFileSync(process.argv[outAt + 1], `${clean}\n`);
}
