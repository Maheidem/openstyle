// The named fictional data scenarios (specs/proto-tool.md "Scenarios").
// Static, so `scenarios`, `new` and `check` never load a seed module.

export type Scenario = {
  id: string;
  description: string;
  route: string;
  module: string;
};

export const SCENARIOS: Scenario[] = [
  {
    id: "review-full",
    description:
      "complete UI review seed: dictations, meetings, folders, Ask threads, vocabulary, People dossiers & flags on",
    route: "/today",
    module: "./review-full.mts",
  },
  {
    id: "demo",
    description:
      "busy account: history, summarized meetings, colored folders, tags",
    route: "/meetings",
    module: "./demo.mts",
  },
  {
    id: "meeting-speakers",
    description:
      "one meeting with 14 lines: Me, unnamed Them 1 and Them 2, one unidentified line, calendar link",
    route: "/meetings",
    module: "./meeting-speakers.mts",
  },
  {
    id: "meetings-empty",
    description: "no meetings, no folders (first-run meetings page)",
    route: "/meetings",
    module: "./meetings-empty.mts",
  },
  {
    id: "dictation-history",
    description: "25 dictations in 3 languages over 5 days",
    route: "/",
    module: "./dictation-history.mts",
  },
];

/** Loads a scenario's `seed(dbPath)`; undefined for an unknown id. */
export async function loadSeed(
  id: string,
): Promise<((dbPath: string) => void) | undefined> {
  const s = SCENARIOS.find((x) => x.id === id);
  if (!s) return undefined;
  const mod = await import(new URL(s.module, import.meta.url).href);
  return mod.seed;
}
