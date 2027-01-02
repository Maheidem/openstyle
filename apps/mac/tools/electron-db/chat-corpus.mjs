// The fictional meetings and the 147 searches of the old chat eval. They left `main` with pull request 466, so they
// come from the history of git.
//
//   node chat-corpus.mjs <file>             fills the database of the app, and prints one search for each line
//   node chat-corpus.mjs <file> questions   the same, and prints one of the 190 questions for each line
import { execFileSync } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve, sep } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { repo, vec0 } from "./source.mjs";

const COMMIT = "5f1a5103~1";
const path = process.argv[2];
const temporary = realpathSync(tmpdir()) + sep;
if (!realpathSync(dirname(resolve(path))).startsWith(temporary))
  throw new Error("The database must be in the temporary folder.");

const folder = mkdtempSync(join(temporary, "chat-corpus-"));
const git = (file) =>
  execFileSync("git", ["show", `${COMMIT}:scripts/chat-eval/${file}`], {
    cwd: repo,
  });
for (const file of ["bank", "corpus", "gold", "keys", "router-data", "types"])
  writeFileSync(join(folder, `${file}.mts`), git(`${file}.mts`));
writeFileSync(join(folder, "router-heldout.json"), git("router-heldout.json"));
const { buildCorpus, summaryJson, summaryMarkdown } = await import(
  join(folder, "corpus.mts")
);
const { buildGold } = await import(join(folder, "gold.mts"));
rmSync(folder, { recursive: true });

const corpus = buildCorpus();
const db = new DatabaseSync(path, { allowExtension: true });
db.loadExtension(vec0);
db.exec("PRAGMA foreign_keys = ON; BEGIN");
const add = (table, row) => {
  const names = Object.keys(row);
  db.prepare(
    `INSERT OR IGNORE INTO ${table} (${names}) VALUES (${names.map(() => "?")})`,
  ).run(...Object.values(row));
};
for (const { id, name, description } of corpus.folders)
  add("meeting_folders", {
    id,
    name,
    description,
    created_at: 1,
    updated_at: 1,
  });
for (const m of corpus.meetings) {
  add("meetings", {
    id: m.id,
    title: m.title,
    started_at: m.startedAt,
    ended_at: m.startedAt + m.durationMs,
    duration_ms: m.durationMs,
    status: "summarized",
    language: m.lang === "pt" ? "pt" : "en",
    folder_id: m.folderId,
    created_at: m.startedAt,
  });
  for (const s of m.segments)
    add("meeting_segments", {
      id: s.id,
      meeting_id: m.id,
      source: s.source,
      idx: s.idx,
      start_ms: s.startMs,
      end_ms: s.endMs,
      text: s.text,
      status: "ok",
      speaker_label: s.speakerLabel,
    });
  for (const s of m.speakers)
    add("meeting_speakers", {
      meeting_id: m.id,
      speaker_label: s.label,
      display_name: s.displayName,
      updated_at: 1,
    });
  add("meeting_summaries", {
    meeting_id: m.id,
    markdown: summaryMarkdown(m),
    summary_json: JSON.stringify(summaryJson(m)),
    created_at: 1,
  });
  for (const t of m.tags) {
    add("tags", { id: `tag-${t}`, name: t, created_at: 1 });
    add("meeting_tags", {
      meeting_id: m.id,
      tag_id: `tag-${t}`,
      source: "user",
      created_at: 1,
    });
  }
}
db.exec("COMMIT");
db.close();
const places = new Map();
for (const m of corpus.meetings)
  places.set(
    m.id,
    m.segments.map((s) => s.id),
  );
if (process.argv[3] === "questions") {
  for (const q of buildGold(corpus).questions)
    console.log(`\u001e${JSON.stringify(q)}`);
  process.exit();
}
for (const q of buildGold(corpus).retrieval) {
  const good = q.gold.map((g) => `${g.meetingId}-s${g.segmentIdx}`);
  console.log(`\u001e${JSON.stringify({ ...q, good })}`);
}
