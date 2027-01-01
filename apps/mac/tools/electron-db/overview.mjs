// The overview of a folder as the Electron app makes it, for the tests of openstyle-core. All data is fictional.
//
//   node overview.mjs <file> < steps    one JSON array for each line: [rule, …arguments]. One result for each.
import { readFileSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve, sep } from "node:path";
import { server, vec0 } from "./source.mjs";

const path = process.argv[2];
const folder = realpathSync(dirname(resolve(path)));
if (!folder.startsWith(realpathSync(tmpdir()) + sep))
  throw new Error("The database must be in the temporary folder.");
process.env.OPENSTYLE_DB_PATH = path;
process.env.OPENSTYLE_SQLITE_VEC_PATH = vec0;
const { getDb, closeDb } = await server("db.ts");
const overview = await server("meetings/folder-overview.ts");
const standing = await server("meetings/folder-standing.ts");
const description = await server("meetings/folder-description.ts");
const { callStructured } = await server("llm/gateway.ts");
const { stopMlxLlmWorker } = await server("mlx-llm/server.ts");
const { realSleep } = await server("meetings/workflow/context.ts");
const db = getDb();
const row = (id) =>
  db.prepare("SELECT id, name FROM meeting_folders WHERE id = ?").get(id);
const deps = { db, callStructured, sleep: realSleep, now: Date.now };
const written = (job) =>
  job.then(
    (r) => ({
      status: r.status,
      text: r.standing?.bullets ?? r.description ?? null,
    }),
    () => ({ status: "failed", text: null }),
  );
const rules = {
  overview: (id) => overview.buildFolderOverview(db, id),
  standing: (id) => standing.readStanding(db, id),
  input: (id) => {
    const input = standing.buildStandingInput(db, id);
    return input && { ...input, meetingIdByAlias: [...input.meetingIdByAlias] };
  },
  done: (id, key, on) => overview.setActionItemDone(db, id, key, on, 9),
  write: (id) =>
    written(
      standing.writeFolderStanding(row(id), deps, AbortSignal.timeout(6e4)),
    ),
  suggest: (id) =>
    written(
      description.suggestFolderDescription(
        row(id),
        deps,
        AbortSignal.timeout(6e4),
      ),
    ),
  hide: (id, kind, key, on) =>
    overview.setOverviewItemDismissed(db, id, kind, key, on, 9),
};
for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
  const [rule, ...values] = JSON.parse(line);
  console.log(
    `\u001e${JSON.stringify((await rules[rule](...values)) ?? null)}`,
  );
}
await stopMlxLlmWorker();
closeDb();
process.exit();
