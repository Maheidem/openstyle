import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { parseSpec } from "./spec.mts";

const EX = join(dirname(fileURLToPath(import.meta.url)), "examples");
const BASE = `topic: t
title: T
scenario: meeting-speakers
states:
  - id: a
  - id: b
`;

function errorsOf(text: string, opt = {}): string[] {
  const r = parseSpec(text, { folderName: "t", ...opt });
  assert.equal(r.ok, false, "expected errors");
  return r.ok ? [] : r.errors;
}

function only(text: string): string {
  const errs = errorsOf(text);
  assert.equal(errs.length, 1, errs.join("\n"));
  assert.match(errs[0], /^ERROR spec\.yaml:\d+ .*: .*\. Fix: .+$/);
  return errs[0];
}

test("every example parses", () => {
  const files = readdirSync(EX).filter((f) => f.endsWith(".yaml"));
  assert.equal(files.length, 3);
  for (const f of files) {
    const r = parseSpec(readFileSync(join(EX, f), "utf8"), {
      folderName: basename(f, ".yaml"),
    });
    assert.ok(r.ok, `${f}: ${r.ok ? "" : r.errors.join("\n")}`);
  }
});

test("defaults: size, themes, route from the scenario", () => {
  const r = parseSpec(BASE, { folderName: "t" });
  assert.ok(r.ok);
  assert.deepEqual(r.spec.size, { width: 1440, height: 900 });
  assert.deepEqual(r.spec.themes, ["dark"]);
  assert.equal(r.spec.route, "/meetings");
  assert.deepEqual(r.spec.edits, []);
});

test("unknown op lists the valid ops", () => {
  const e = only(`${BASE}edits:\n  - target: { testid: x }\n    colour: red\n`);
  assert.match(
    e,
    /^ERROR spec\.yaml:9 edits\.0\.colour: unknown op 'colour'\. Fix: valid: text, style/,
  );
});

test("two ops in one edit", () => {
  const e = only(
    `${BASE}edits:\n  - target: { testid: x }\n    text: a\n    hide: true\n`,
  );
  assert.match(
    e,
    /^ERROR spec\.yaml:8 edits\.0: 2 ops in one edit \(text, hide\)/,
  );
});

test("goto to unknown state", () => {
  const e = only(
    `${BASE}interactions:\n  - on: { key: Escape }\n    do: [{ goto: nope }]\n`,
  );
  assert.match(
    e,
    /^ERROR spec\.yaml:9 interactions\.0\.do\.0\.goto: goto to unknown state 'nope'\. Fix: known states: a, b$/,
  );
});

test("edit.states names an unknown state", () => {
  const e = only(
    `${BASE}edits:\n  - states: [a, zz]\n    target: { testid: x }\n    hide: true\n`,
  );
  assert.match(
    e,
    /^ERROR spec\.yaml:8 edits\.0\.states\.1: unknown state 'zz'/,
  );
});

test("nth < 0", () => {
  const e = only(
    `${BASE}edits:\n  - target: { testid: x, nth: -1 }\n    hide: true\n`,
  );
  assert.match(
    e,
    /^ERROR spec\.yaml:8 edits\.0\.target\.nth: nth must be an integer ≥ 0/,
  );
});

test("bad size", () => {
  const e = only(BASE.replace("states:", "size: 100x5000\nstates:"));
  assert.match(
    e,
    /^ERROR spec\.yaml:4 size: bad size '100x5000'\. Fix: use WxH with 480 ≤ W,H ≤ 3000/,
  );
});

test("all in a step, nth with all", () => {
  const step = only(
    BASE.replace(
      "  - id: b\n",
      "  - id: b\n    steps:\n      - click: { testid: x, all: true }\n",
    ),
  );
  assert.match(
    step,
    /states\.1\.steps\.0\.click\.all: `all` is not allowed in a step target/,
  );
  const both = only(
    `${BASE}edits:\n  - target: { testid: x, nth: 1, all: true }\n    hide: true\n`,
  );
  assert.match(both, /edits\.0\.target\.all: nth and all together/);
});

test("more than 4 states, duplicate ids", () => {
  const five = `topic: t\ntitle: T\nscenario: demo\nstates:\n${["a", "b", "c", "d", "e"].map((s) => `  - id: ${s}\n`).join("")}`;
  assert.match(only(five), /^ERROR spec\.yaml:5 states: more than 4 states/);
  assert.match(
    only(BASE.replace("id: b", "id: a")),
    /^ERROR spec\.yaml:6 states\.1\.id: duplicate state id 'a'/,
  );
});

test("topic must equal the folder, scenario must exist", () => {
  const errs = errorsOf(BASE.replace("meeting-speakers", "nope"), {
    folderName: "other",
  });
  assert.equal(errs.length, 2);
  assert.match(
    errs[0],
    /^ERROR spec\.yaml:1 topic: topic 't' is not the folder name 'other'\. Fix: set topic: other$/,
  );
  assert.match(
    errs[1],
    /^ERROR spec\.yaml:3 scenario: unknown scenario 'nope'\. Fix: use one of: review-full, demo, meeting-speakers, meetings-empty, dictation-history$/,
  );
});

test("script file must exist; YAML syntax errors carry a line", () => {
  const e = errorsOf(`${BASE}script: s.js\n`, { scriptExists: () => false });
  assert.match(
    e[0],
    /^ERROR spec\.yaml:7 script: script file 's\.js' not found/,
  );
  assert.match(
    errorsOf("topic: [a\n")[0],
    /^ERROR spec\.yaml:\d+: YAML syntax/,
  );
});
