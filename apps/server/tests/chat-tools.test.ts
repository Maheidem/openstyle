import { beforeEach, describe, expect, it, vi } from "vitest";
import { createAskTools } from "../src/lib/chat/chat-tools.js";
import { loadScopeItems } from "../src/lib/chat/items.js";
import {
  listPeopleInScope,
  loadMeetingSummaryText,
  loadTranscriptBlocks,
  scopeMeetingIds,
} from "../src/lib/chat/tools.js";
import { SourceMap, type TurnScope } from "../src/lib/chat/types.js";
import { getDb } from "../src/lib/db.js";
import { ftsUpsertChunks } from "../src/lib/search/fts.js";
import {
  insertSegment,
  insertSpeaker,
  resetMeetingTables,
} from "./helpers/meetings-db.js";

const db = () => getDb();

const T1 = Date.UTC(2026, 2, 1, 10, 0);
const T2 = Date.UTC(2026, 2, 10, 10, 0);

function seedData() {
  db()
    .prepare(
      "INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES ('f1','Harbor',NULL,NULL,1,1)",
    )
    .run();
  db()
    .prepare(
      "INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES ('f1-sub','Docks',NULL,'f1',1,1)",
    )
    .run();
  db()
    .prepare(
      "INSERT INTO meetings (id, title, status, started_at, created_at, folder_id) VALUES ('m1','Kickoff','summarized',?, ?, 'f1')",
    )
    .run(T1, T1);
  db()
    .prepare(
      "INSERT INTO meetings (id, title, status, started_at, created_at, folder_id) VALUES ('m2','Permits','summarized',?, ?, 'f1-sub')",
    )
    .run(T2, T2);
  db()
    .prepare(
      "INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, llm_model, created_at) VALUES ('m1', ?, 'Overview 1', 'test', ?)",
    )
    .run(
      JSON.stringify({
        overview: "Kickoff discussed moorings.",
        keyPoints: ["Mooring slots assigned"],
        decisions: ["Approve south dock"],
        actionItems: [{ task: "Order tide chart", owner: "Alice", due: "Fri" }],
        openQuestions: ["Permit lead time?"],
      }),
      T1,
    );
  insertSpeaker("m1", "Them 1", { displayName: "Alice" });
  insertSegment({
    id: "m1-s1",
    meetingId: "m1",
    idx: 0,
    startMs: 0,
    endMs: 5_000,
    text: "South dock is approved.",
    speakerLabel: "Them 1",
  });
  insertSegment({
    id: "m1-s2",
    meetingId: "m1",
    idx: 1,
    startMs: 20 * 60_000,
    endMs: 20 * 60_000 + 5_000,
    text: "Later discussion at minute twenty.",
    speakerLabel: "Them 1",
  });

  const info = db()
    .prepare(
      `INSERT INTO meeting_chunks
         (meeting_id, ordinal, segment_ids, char_start, char_end, start_ms, end_ms, token_estimate, text_hash, model_id, created_at, kind)
       VALUES ('m1', 0, '["m1-s1"]', 0, 23, 0, 5000, 6, 'hm1', 'test', ?, 'transcript')`,
    )
    .run(T1);
  ftsUpsertChunks(db(), [
    {
      id: Number(info.lastInsertRowid),
      text: "South dock is approved by Alice.",
      title: "Kickoff",
    },
  ]);
}

beforeEach(() => {
  resetMeetingTables();
  seedData();
});

describe("chat helpers (tools.ts & items.ts)", () => {
  it("resolves scope meetings including child folders, people, summaries, transcript slices, and items", () => {
    const scope: TurnScope = { kind: "folder", id: "f1" };
    const ids = scopeMeetingIds(db(), scope);
    expect(ids).toEqual(["m1", "m2"]);

    const people = listPeopleInScope(db(), scope);
    expect(people.map((p) => p.name)).toContain("Alice");

    const sum = loadMeetingSummaryText(db(), "m1");
    expect(sum?.text).toContain("Approve south dock");
    expect(sum?.text).toContain("Order tide chart");

    const slice = loadTranscriptBlocks(db(), "m1", {
      fromMs: 0,
      toMs: 15 * 60_000,
    });
    expect(slice).toHaveLength(1);
    expect(slice[0]?.text).toContain("Alice: South dock is approved.");

    const items = loadScopeItems(db(), ids, { owner: "Alice" });
    expect(items).toHaveLength(1);
    expect(items[0]?.text).toBe("Order tide chart");
  });
});

describe("createAskTools", () => {
  it("executes search (FTS fallback), read_meeting, list_meetings, and list_items and registers sources", async () => {
    const sources = new SourceMap();
    const steps: {
      stage: "plan" | "tool" | "answer" | "research";
      name: string;
      rows: number;
      ms: number;
      note: string | null;
    }[] = [];

    const tools = createAskTools({
      db: db(),
      scope: { kind: "folder", id: "f1" },
      sources,
      signal: new AbortController().signal,
      steps,
      deps: {
        retrieve: vi.fn().mockResolvedValue({ status: "unavailable" }),
        hitText: () => "South dock is approved by Alice.",
      },
    });

    const exec = <T>(
      name: keyof typeof tools,
      input: unknown,
    ): Promise<string> =>
      (
        tools[name] as unknown as {
          execute: (i: unknown) => Promise<T>;
        }
      ).execute(input) as Promise<string>;

    const searchOut = await exec<string>("search", { query: "south dock" });
    expect(searchOut).toContain("[S1]");
    expect(searchOut).toContain("South dock is approved by Alice.");

    const readSum = await exec<string>("read_meeting", {
      meeting_id: "m1",
      part: "summary",
    });
    expect(readSum).toContain("Approve south dock");

    const readSlice = await exec<string>("read_meeting", {
      meeting_id: "m1",
      part: "transcript",
      from_minute: 15,
    });
    expect(readSlice).toContain("Later discussion at minute twenty.");

    const listedMeetings = await exec<string>("list_meetings", {
      date_from: "2026-03-05",
    });
    expect(listedMeetings).toContain("Permits");
    expect(listedMeetings).not.toContain("Kickoff");

    const listedItems = await exec<string>("list_items", {
      kind: "action",
      status: "open",
    });
    expect(listedItems).toContain("Order tide chart");
    expect(sources.allCites().length).toBeGreaterThanOrEqual(3);
    expect(steps.map((s) => s.name)).toEqual([
      "search",
      "read_meeting",
      "read_meeting",
      "list_meetings",
      "list_items",
    ]);
  });
});
