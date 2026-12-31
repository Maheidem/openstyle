// The database code of the Electron app, for the tests of openstyle-db. All data is fictional.
//
//   node electron-db.mjs make  <new file> [chunks]   a database that the server code made and filled
//   node electron-db.mjs check <file>                what the server code reads from it, as JSON
//
// It runs apps/server/src directly, so a new schema in the server shows up in the Rust tests.
import { existsSync, realpathSync } from "node:fs";
import { registerHooks } from "node:module";
import { tmpdir } from "node:os";
import { dirname, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
registerHooks({
  resolve(specifier, context, next) {
    // The packages point to dist/. The source needs no build step.
    const own = /^@openstyle\/(\w+)$/.exec(specifier)?.[1];
    if (own)
      return next(
        pathToFileURL(`${repo}/packages/${own}/src/index.ts`).href,
        context,
      );
    try {
      return next(specifier, context);
    } catch (error) {
      if (!/^\.\.?\/.*\.js$/.test(specifier)) throw error;
      return next(`${specifier.slice(0, -3)}.ts`, context);
    }
  },
});

const [mode, path, count = "200"] = process.argv.slice(2);
// Only a temporary folder. The data of a person is never there.
const folder = realpathSync(dirname(resolve(path)));
if (!folder.startsWith(realpathSync(tmpdir()) + sep))
  throw new Error("The database must be in the temporary folder.");
if (mode === "make" && existsSync(path)) throw new Error("The file exists.");
if (mode === "check" && !existsSync(path)) throw new Error("No such file.");

process.env.OPENSTYLE_DB_PATH = path;
process.env.OPENSTYLE_SQLITE_VEC_PATH = `${repo}/apps/electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib`;
const server = (file) => import(`${repo}/apps/server/src/lib/${file}`);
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
