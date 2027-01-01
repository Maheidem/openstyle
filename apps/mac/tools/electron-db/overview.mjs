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
const db = getDb();
const rules = {
  overview: (id) => overview.buildFolderOverview(db, id),
  standing: (id) => standing.readStanding(db, id),
  input: (id) => {
    const input = standing.buildStandingInput(db, id);
    return input && { ...input, meetingIdByAlias: [...input.meetingIdByAlias] };
  },
  done: (id, key, on) => overview.setActionItemDone(db, id, key, on, 9),
  hide: (id, kind, key, on) =>
    overview.setOverviewItemDismissed(db, id, kind, key, on, 9),
};
for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
  const [rule, ...values] = JSON.parse(line);
  console.log(`\u001e${JSON.stringify(rules[rule](...values) ?? null)}`);
}
closeDb();
