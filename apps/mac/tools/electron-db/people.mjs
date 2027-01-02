// Persons and voices as the Electron app handles them, for the tests of openstyle-core. All data is fictional.
//
//   node people.mjs <file> < steps    one JSON array for each line: [rule, …arguments]. One result for each.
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
const voices = await server("meetings/speaker-auto-id.ts");
const people = await server("meetings/people-insights.ts");
const names = await server("meetings/speaker-names.ts");
const dossier = await server("meetings/person-dossier.ts");
const db = getDb();
const id = (name) =>
  db
    .prepare("SELECT id FROM speaker_voiceprints WHERE name_norm = ?")
    .get(voices.normalizeName(name))?.id ?? "gone";
const place = ([meetingId, speakerLabel]) => ({ meetingId, speakerLabel });
const bytes = (wav) => wav && Buffer.from(wav).toString("base64");
const rules = {
  overview: () => people.getPeopleOverview(db),
  detail: (name) => people.getPersonDetail(db, id(name)),
  confirm: (p, displayName) =>
    people.confirmSpeakerMatch(db, { ...place(p), displayName }),
  confirmAll: (all, displayName) =>
    people.assignUnknownCluster(db, {
      displayName,
      appearances: all.map(place),
    }),
  refuse: (p) => people.unassignSpeakerMatch(db, place(p)),
  refuseQuestion: (p) => people.dismissSpeakerSuggestion(db, place(p)),
  noise: (all) => people.markSpeakersAsNoise(db, all.map(place)),
  sample: (meeting, label) =>
    bytes(people.extractSpeakerAudioClip(db, meeting, label)),
  personSample: (name) =>
    bytes(people.extractVoiceprintAudioClip(db, id(name))),
  // The native app keeps the old name as another name. Else the person loses the meetings.
  rename: (name, next) => {
    const person = id(name);
    const old = db
      .prepare(
        "SELECT display_name AS name, aliases_json AS aliases FROM speaker_voiceprints WHERE id = ?",
      )
      .get(person);
    if (!voices.renameVoiceprint(db, person, next).ok) return false;
    const all = [...voices.parseAliases(old.aliases), old.name];
    return Boolean(voices.updateVoiceprintAliases(db, person, all));
  },
  aliases: (name, all) =>
    Boolean(voices.updateVoiceprintAliases(db, id(name), all)),
  merge: (from, into) => voices.mergeVoiceprints(db, id(from), id(into)).ok,
  different: (a, b) => people.dismissDuplicatePair(db, id(a), id(b)),
  owner: (name, on) => voices.setOwnerVoiceprint(db, id(name), on),
  forget: (name) => voices.deleteVoiceprint(db, id(name)),
  write: (name) =>
    dossier.generatePersonDossier(db, id(name), { force: true }).then(
      (d) => Boolean(d),
      () => false,
    ),
  notes: (name, text) =>
    Boolean(dossier.savePersonDossierNotes(db, id(name), text)),
  hide: (name, section, item) =>
    Boolean(dossier.dismissPersonDossierItem(db, id(name), section, item)),
  change: (name, section, item, text) =>
    Boolean(dossier.editPersonDossierItem(db, id(name), section, item, text)),
  match: () => people.matchAllUnnamedMeetings(db),
  // Its route takes the spaces away.
  name: (p, name) =>
    names.patchMeetingSpeaker(db, p[0], p[1], { displayName: name.trim() }).ok,
  same: (p, mergedInto) =>
    names.patchMeetingSpeaker(db, p[0], p[1], { mergedInto }).ok,
};
for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
  const [rule, ...values] = JSON.parse(line);
  const result = (await rules[rule](...values)) ?? null;
  console.log(`\u001e${JSON.stringify(result)}`);
}
closeDb();
// A long answer is still on its way.
process.stdout.write("", () => process.exit());
