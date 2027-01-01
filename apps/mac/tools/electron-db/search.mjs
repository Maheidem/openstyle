// The search of the Electron app, for the tests of openstyle-core, with a false model. All data is fictional.
//
//   node search.mjs <file> index              makes the index of all meetings
//   node search.mjs <file> ask < questions    what it finds, one JSON line for each
//   node search.mjs <file> memory < meetings  what a summary reads of earlier meetings
//
// The environment gives the false programs and the folder of the models.
import { readFileSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve, sep } from "node:path";
import { server, vec0 } from "./source.mjs";

const [path, mode] = process.argv.slice(2);
const folder = realpathSync(dirname(resolve(path)));
if (!folder.startsWith(realpathSync(tmpdir()) + sep))
  throw new Error("The database must be in the temporary folder.");

process.env.OPENSTYLE_DB_PATH = path;
process.env.OPENSTYLE_SQLITE_VEC_PATH = vec0;
const { getDb, closeDb } = await server("db.ts");
const { indexMeeting } = await server("search/indexer.ts");
const { retrieve, hitText } = await server("search/retrieve.ts");
const { stopMlxEmbedWorker } = await server("mlx-embed/server.ts");
const { stopMlxRerankWorker } = await server("mlx-rerank/server.ts");
const db = getDb();
const say = (value) => console.log(`\u001e${JSON.stringify(value)}`);

if (mode === "index") {
  for (const { id } of db.prepare("SELECT id FROM meetings ORDER BY id").all())
    say([id, await indexMeeting(id)]);
} else if (mode === "memory") {
  const { loadFolderMemory } = await server(
    "meetings/workflow/folder-memory.ts",
  );
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean))
    say(await loadFolderMemory(db, JSON.parse(line)));
} else {
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
    const found = await retrieve(JSON.parse(line));
    if (found.status !== "ok") throw new Error(JSON.stringify(found));
    say(
      found.hits.map((h) => [
        h.meetingId,
        h.ordinal,
        h.kind,
        h.startMs,
        h.score,
        h.rerankScore ?? null,
        hitText(h, 400),
      ]),
    );
  }
}
await stopMlxEmbedWorker();
await stopMlxRerankWorker();
closeDb();
process.exit();
