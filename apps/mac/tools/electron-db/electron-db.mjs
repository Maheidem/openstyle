// The database code of the Electron app, for the tests of openstyle-db. All data is fictional.
//
//   node electron-db.mjs make  <new file> [chunks]   a database that the server code made and filled
//   node electron-db.mjs check <file>                what the server code reads from it, as JSON
//   node electron-db.mjs find <file> < questions     what its search finds, one JSON line for each
//   node electron-db.mjs dictation <file>            the same for the rows of a dictation
//
// It runs apps/server/src directly, so a new schema in the server shows up in the Rust tests.
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve, sep } from "node:path";
import { server, vec0 } from "./source.mjs";

const [mode, path, count = "200"] = process.argv.slice(2);
// Only a temporary folder. The data of a person is never there.
const folder = realpathSync(dirname(resolve(path)));
if (!folder.startsWith(realpathSync(tmpdir()) + sep))
  throw new Error("The database must be in the temporary folder.");
if (mode === "make" && existsSync(path)) throw new Error("The file exists.");
if (mode !== "make" && !existsSync(path)) throw new Error("No such file.");

process.env.OPENSTYLE_DB_PATH = path;
process.env.OPENSTYLE_SQLITE_VEC_PATH = vec0;
const { getDb, withTransaction, closeDb } = await server("db.ts");
const vec = await server("search/vec-store.ts");
const fts = await server("search/fts.ts");
const { isVecReady } = await server("search/extension.ts");
const db = getDb();
if (!isVecReady()) throw new Error("sqlite-vec did not load");

/** One direction for each id, with the same rule in the Rust tests. */
const vector = (id) =>
  Int8Array.from(
    { length: vec.VEC_DIMS },
    (_, i) => ((id * 31 + i * i * ((id % 7) + 1)) % 255) - 127,
  );
const MODEL = "fictional-embedder";

if (mode === "make") {
  const { fill } = await import("./fill.mjs");
  withTransaction(db, () =>
    fill({ db, vec, fts, vector, model: MODEL, chunks: Number(count) }),
  );
} else if (mode === "dictation") {
  const { readSetting } = await server("db.ts");
  const { getLanguagesSetting } = await server("language.ts");
  const { loadVocabularyEntries } = await server("vocabulary.ts");
  const { getDefaultModels } = await server("providers.ts");
  const { findOwnServerByUrl } = await server("own-servers.ts");
  const { countFixes } = await server("fixes.ts");
  const history = db
    .prepare(
      "SELECT raw_text, cleaned_text, language, voice_model, audio_duration_ms, fixes_count, cleanup_skipped FROM transcription_history ORDER BY id DESC",
    )
    .get();
  console.log(
    JSON.stringify({
      languages: getLanguagesSetting(),
      theme: readSetting("theme") ?? null,
      fixes: countFixes(history.raw_text, history.cleaned_text),
      vocabulary: loadVocabularyEntries(),
      voice: getDefaultModels().voice,
      server: findOwnServerByUrl("http://localhost:1/v1"),
      history,
    }),
  );
} else if (mode === "find") {
  const { moveMeetingIndex } = await server("search/indexer.ts");
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
    const { rule, ...q } = JSON.parse(line);
    const answer = {
      nearest: () =>
        vec
          .knn(db, { ...q, vector: vector(q.of) })
          .map((h) => [h.chunkId, h.meetingId, h.distance]),
      words: () =>
        fts
          .ftsSearch(db, q)
          .map((h) => [h.chunkId, h.meetingId, h.ordinal, h.kind, h.startMs]),
      move: () => moveMeetingIndex(db, q.meeting, q.folder),
    }[rule]();
    console.log(`\u001e${JSON.stringify(answer)}`);
  }
} else {
  const one = (sql, ...values) =>
    Object.values(db.prepare(sql).get(...values))[0];
  const search = (text) =>
    fts.ftsSearch(db, { text, k: 5 }).map((hit) => hit.chunkId);
  const history = (text) =>
    db
      .prepare(
        "SELECT rowid AS id FROM transcription_history_fts WHERE transcription_history_fts MATCH ? ORDER BY rowid",
      )
      .all(text)
      .map((row) => row.id);
  const probe = Number(one("SELECT max(id) FROM meeting_chunks"));
  console.log(
    JSON.stringify({
      schema: one("SELECT version FROM schema_version"),
      integrity: one("PRAGMA integrity_check"),
      chunks: one("SELECT count(*) FROM meeting_chunks"),
      vectors: one("SELECT count(*) FROM meeting_chunk_vec"),
      last_chunk: probe,
      nearest: vec
        .knn(db, { vector: vector(probe), k: 1, modelId: MODEL })
        .map((hit) => hit.chunkId),
      words: search("zebra"),
      part_of_word: history("ebr"),
      terms: db
        .prepare("SELECT term FROM vocabulary ORDER BY id")
        .all()
        .map((row) => row.term),
    }),
  );
}
closeDb();
