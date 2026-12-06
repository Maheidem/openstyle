import {
  createServer,
  type IncomingMessage,
  type Server,
  type ServerResponse,
} from "node:http";
import type { Socket } from "node:net";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";

// Fixture of the Ask tab E2E spec (tests/meeting-ask-tab.test.ts): a fake
// OpenAI-compatible LLM server and a seeded set of fictional meetings. All
// text is fictional. The fake needs no model and no GPU, so CI can run it.

// ---------------------------------------------------------------------------
// Fictional data
// ---------------------------------------------------------------------------

export const FOLDER_ID = "ask-folder-orchid";
export const FOLDER_NAME = "Orchid project";

export const DECISION_TEXT = "Move the beta launch to Friday 14 November.";
export const ACTION_TASK = "Send the vendor contract draft to legal";
export const ACTION_OWNER = "Dana Reyes";
export const OPEN_QUESTION = "Who pays for the extra test devices?";

export interface SeedMeeting {
  id: string;
  title: string;
  /** Start time of the meeting, ms since the epoch. */
  startedAt: number;
  overview: string;
  keyPoints: string[];
  decisions: string[];
  actionItems: { task: string; owner: string | null; due: string | null }[];
  openQuestions: string[];
  /** Topic lines. The seed adds filler lines around them. */
  topics: string[];
}

const DAY = 86_400_000;
const BASE = Date.UTC(2026, 9, 12, 9, 0, 0);

export const MEETINGS: SeedMeeting[] = [
  {
    id: "ask-m-weekly",
    title: "Weekly sync",
    startedAt: BASE,
    overview:
      "The team reviewed the beta plan and agreed on a new launch date. Dana will send the vendor contract draft to legal.",
    keyPoints: [
      "The test build passed the smoke checks on Monday",
      "The vendor needs the signed contract before the first delivery",
    ],
    decisions: [DECISION_TEXT],
    actionItems: [
      { task: ACTION_TASK, owner: ACTION_OWNER, due: "2026-11-07" },
      {
        task: "Book the demo room for the launch",
        owner: "Tomas Weber",
        due: null,
      },
    ],
    openQuestions: [OPEN_QUESTION],
    topics: [
      "I think we should move the beta launch to Friday the fourteenth of November, because the test devices arrive late.",
      "Agreed. The smoke checks passed on Monday, so the build itself is not the problem for the launch date.",
      "Dana, can you send the vendor contract draft to legal this week? They need it before the first delivery.",
      "Yes, I will send it by the seventh of November. I already have the draft from the vendor.",
      "We still do not know who pays for the extra test devices. Finance has not answered yet.",
      "Let us write that down as an open question and ask finance again on Thursday.",
      "Tomas, please book the demo room for the launch. The big room on the second floor is free that Friday.",
    ],
  },
  {
    id: "ask-m-vendor",
    title: "Vendor review",
    startedAt: BASE + 3 * DAY,
    overview:
      "The team compared two vendor offers for the sensor board and chose the cheaper offer with the longer warranty.",
    keyPoints: [
      "Vendor A is faster but has a one year warranty",
      "Vendor B has a three year warranty and a lower unit price",
    ],
    decisions: ["Order the first batch of 200 sensor boards from Vendor B."],
    actionItems: [
      {
        task: "Confirm the delivery date with Vendor B",
        owner: "Dana Reyes",
        due: "2026-10-20",
      },
    ],
    openQuestions: ["Does Vendor B ship to the east warehouse?"],
    topics: [
      "Vendor A can deliver in two weeks, but the warranty is only one year, and that worries me for the field units.",
      "Vendor B quotes a lower unit price and a three year warranty, but delivery takes five weeks.",
      "I prefer Vendor B. The field units will run for years, and a long warranty saves us repair work.",
      "Then we order the first batch of 200 sensor boards from Vendor B and keep Vendor A as a backup.",
      "Dana, please confirm the delivery date with Vendor B by the twentieth of October.",
      "We also need to know if Vendor B ships to the east warehouse, because the west dock is full.",
    ],
  },
  {
    id: "ask-m-roadmap",
    title: "Roadmap check",
    startedAt: BASE + 6 * DAY,
    overview:
      "The team checked the roadmap for the next quarter and moved the reporting feature to the second sprint.",
    keyPoints: [
      "The reporting feature needs two more weeks of design",
      "Support asked for a status page before the launch",
    ],
    decisions: ["Move the reporting feature to the second sprint."],
    actionItems: [
      {
        task: "Draft the status page text",
        owner: "Tomas Weber",
        due: "2026-10-30",
      },
    ],
    openQuestions: ["Should the status page show the uptime history?"],
    topics: [
      "The reporting feature needs two more weeks of design, so I suggest we move it to the second sprint.",
      "That works for me. The launch work is already heavy, and the reports are not needed on day one.",
      "Support asked for a public status page before the launch. Tomas, can you draft the text this month?",
      "Sure, I will have a first version by the thirtieth of October.",
      "Should the status page show the uptime history, or only the current state? I have no strong view.",
    ],
  },
];

// ---------------------------------------------------------------------------
// Fictional data of P2 (spec 11.6): a second folder and one unfiled meeting.
// ---------------------------------------------------------------------------

export const HARBOR_FOLDER_ID = "ask-folder-harbor";
export const HARBOR_FOLDER_NAME = "Harbor pricing";
/** A fact that only the Harbor folder holds. The Orchid meetings never say it. */
export const FERRY_QUESTION = "What is the ferry quote for the harbor crane?";
export const FERRY_TEXT =
  "Ferry quote for the harbor crane: 48 thousand dollars.";
export const UNFILED_ID = "ask-m-hallway";

export const HARBOR_MEETINGS: SeedMeeting[] = [
  {
    id: "ask-m-pricing",
    title: "Pricing review",
    startedAt: BASE + 1 * DAY,
    overview:
      "The harbor team reviewed the crane offers and agreed to ask the ferry company for a firm quote.",
    keyPoints: [
      "The crane supplier raised its list price by six percent",
      "The ferry company can ship the crane parts in one trip",
    ],
    decisions: ["Ask the ferry company for a firm quote for the harbor crane."],
    actionItems: [
      {
        task: "Request the ferry quote for the harbor crane",
        owner: "Mara Lindqvist",
        due: "2026-10-22",
      },
    ],
    openQuestions: ["Does the ferry quote include the port fees?"],
    topics: [
      "The crane supplier raised its list price by six percent, so we should lock the order before the end of the month.",
      "The ferry company can ship all the crane parts in one trip, which saves a second customs check.",
      "Mara, please request the ferry quote for the harbor crane this week, and ask if the port fees are included.",
      "I will send the request today. I expect an answer by the twenty-second of October.",
    ],
  },
  {
    id: "ask-m-quote",
    title: "Quote check",
    startedAt: BASE + 8 * DAY,
    overview:
      "The harbor team compared the ferry quote with the budget and approved the order.",
    keyPoints: ["The ferry quote is inside the budget"],
    decisions: ["Approve the ferry order for the harbor crane."],
    actionItems: [
      {
        task: "Sign the ferry order for the harbor crane",
        owner: "Mara Lindqvist",
        due: "2026-11-03",
      },
    ],
    openQuestions: [],
    topics: [
      FERRY_TEXT,
      "That is inside the budget we agreed in September, so I suggest we approve the order today.",
      "Approved. Mara, please sign the ferry order for the harbor crane before the third of November.",
    ],
  },
];

export const UNFILED_MEETING: SeedMeeting = {
  id: UNFILED_ID,
  title: "Hallway chat",
  startedAt: BASE + 4 * DAY,
  overview: "A short chat about the office move and the new badge system.",
  keyPoints: ["The office move is planned for January"],
  decisions: ["Collect the old badges at the front desk."],
  actionItems: [
    { task: "Order the new badge printer", owner: "Tomas Weber", due: null },
  ],
  openQuestions: ["Who prepares the move checklist?"],
  topics: [
    "The office move is planned for January, and we need the badge printer before then.",
    "Let us collect the old badges at the front desk after the move.",
    "Tomas, please order the new badge printer. I do not know yet who prepares the move checklist.",
  ],
};

const FILLER = [
  "Okay, let me share my screen so everyone sees the same plan.",
  "Can you hear me well? The line was bad a minute ago.",
  "Let us go through the list from the top, and stop if anything looks wrong.",
  "I wrote down the main points in the shared notes, so please check them later.",
  "That is a fair point, and I want to make sure the whole team agrees before we move on.",
  "We have about ten minutes left, so let us keep the next items short.",
  "I will follow up by email after the call with the details we discussed.",
  "Thanks, that was clear. I have no more questions on this item.",
];

const SPEAKERS: { label: string | null; source: "mic" | "system" }[] = [
  { label: null, source: "mic" },
  { label: "1", source: "system" },
  { label: "2", source: "system" },
];

export const SPEAKER_NAMES: Record<string, string> = {
  "1": "Dana Reyes",
  "2": "Tomas Weber",
};

/** About 40 transcript lines for one meeting, with the topic lines inside. */
export function transcriptLines(m: SeedMeeting, total = 40): string[] {
  const lines: string[] = [];
  const every = Math.floor(total / (m.topics.length + 1));
  let topic = 0;
  for (let i = 0; i < total; i++) {
    if (topic < m.topics.length && i > 0 && i % every === 0) {
      lines.push(m.topics[topic++] as string);
    } else {
      lines.push(FILLER[(i + m.id.length) % FILLER.length] as string);
    }
  }
  while (topic < m.topics.length) lines.push(m.topics[topic++] as string);
  return lines;
}

/** The segment id of line `index` of a meeting. */
export function segId(meetingId: string, index: number): string {
  return `${meetingId}-seg-${index}`;
}

export function markdownOf(m: SeedMeeting): string {
  const items = (xs: string[]) => xs.map((x) => `- ${x}`).join("\n");
  return [
    `## Overview\n\n${m.overview}`,
    `## Key points\n\n${items(m.keyPoints)}`,
    `## Decisions\n\n${items(m.decisions)}`,
    `## Action items\n\n${items(
      m.actionItems.map(
        (a) =>
          `${a.task}${a.owner ? ` (${a.owner}${a.due ? `, due ${a.due}` : ""})` : ""}`,
      ),
    )}`,
    `## Open questions\n\n${items(m.openQuestions)}`,
  ].join("\n\n");
}

/**
 * Writes the folder and the meetings into the profile DB. Call it while the
 * app runs. With `extra` it also writes the Harbor folder (two meetings) and
 * one unfiled meeting (P2, spec 11.6).
 */
export function seedAskMeetings(
  userDataDir: string,
  options: { extra?: boolean } = {},
): void {
  const db = new DatabaseSync(join(userDataDir, "freestyle.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    const now = Date.now();
    db.prepare(
      `INSERT INTO meeting_folders (id, name, description, created_at, updated_at)
       VALUES (?, ?, NULL, ?, ?)`,
    ).run(FOLDER_ID, FOLDER_NAME, now, now);
    const all: { m: SeedMeeting; folderId: string | null }[] = MEETINGS.map(
      (m) => ({ m, folderId: FOLDER_ID }),
    );
    if (options.extra) {
      db.prepare(
        `INSERT INTO meeting_folders (id, name, description, created_at, updated_at)
         VALUES (?, ?, NULL, ?, ?)`,
      ).run(HARBOR_FOLDER_ID, HARBOR_FOLDER_NAME, now, now);
      for (const m of HARBOR_MEETINGS)
        all.push({ m, folderId: HARBOR_FOLDER_ID });
      all.push({ m: UNFILED_MEETING, folderId: null });
    }
    for (const { m, folderId } of all) {
      const lines = transcriptLines(m);
      db.prepare(
        `INSERT INTO meetings
           (id, title, started_at, ended_at, duration_ms, status, audio_dir,
            stt_provider, stt_model, language, folder_id, created_at)
         VALUES (?, ?, ?, ?, ?, 'summarized', NULL, 'local-mlx', 'fake-stt',
                 'en', ?, ?)`,
      ).run(
        m.id,
        m.title,
        m.startedAt,
        m.startedAt + lines.length * 12_000,
        lines.length * 12_000,
        folderId,
        m.startedAt,
      );
      const insert = db.prepare(
        `INSERT INTO meeting_segments
           (id, meeting_id, source, idx, start_ms, end_ms, text, status,
            speaker_label)
         VALUES (?, ?, ?, ?, ?, ?, ?, 'ok', ?)`,
      );
      lines.forEach((text, i) => {
        const sp = SPEAKERS[i % SPEAKERS.length] as (typeof SPEAKERS)[number];
        insert.run(
          segId(m.id, i),
          m.id,
          sp.source,
          i,
          i * 12_000,
          i * 12_000 + 11_000,
          text,
          sp.label,
        );
      });
      for (const [label, name] of Object.entries(SPEAKER_NAMES)) {
        db.prepare(
          `INSERT INTO meeting_speakers
             (meeting_id, speaker_label, display_name, updated_at, confirmed_at)
           VALUES (?, ?, ?, ?, ?)`,
        ).run(m.id, label, name, now, now);
      }
      db.prepare(
        `INSERT INTO meeting_summaries
           (meeting_id, markdown, llm_provider, llm_model, created_at,
            summary_json)
         VALUES (?, ?, 'server', 'fake-llm', ?, ?)`,
      ).run(
        m.id,
        markdownOf(m),
        now,
        JSON.stringify({
          overview: m.overview,
          keyPoints: m.keyPoints,
          decisions: m.decisions,
          actionItems: m.actionItems,
          openQuestions: m.openQuestions,
        }),
      );
    }
  } finally {
    db.close();
  }
}

/** The state of the action items of one meeting, as the summary JSON holds them. */
export function readActionItems(
  userDataDir: string,
  meetingId: string,
): { summaryJson: string | null; doneKeys: string[] } {
  const db = new DatabaseSync(join(userDataDir, "freestyle.db"), {
    readOnly: true,
  });
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    const row = db
      .prepare(
        "SELECT summary_json FROM meeting_summaries WHERE meeting_id = ?",
      )
      .get(meetingId) as { summary_json: string | null } | undefined;
    const done = db
      .prepare("SELECT item_key FROM folder_action_item_state WHERE done = 1")
      .all() as { item_key: string }[];
    return {
      summaryJson: row?.summary_json ?? null,
      doneKeys: done.map((d) => d.item_key),
    };
  } finally {
    db.close();
  }
}

// ---------------------------------------------------------------------------
// Fake LLM server
// ---------------------------------------------------------------------------

/** What the fake saw in one request. */
export interface AskRequest {
  n: number;
  /** "native" (has tools), a response_format schema name, or "other". */
  kind:
    | "conversational"
    | "native"
    | "chat_router"
    | "chat_slots"
    | "chat_answer"
    | "chat_synthesis"
    | "chat_map_notes"
    | "chat_reflect"
    | "chat_dig_item"
    | "chat_dig_meeting"
    | "chat_loop_answer"
    | "other";
  system: string;
  /** The text of the last user message. */
  user: string;
  tools: string[];
  /** What the fake answered: a tool name, a schema name or "text". */
  answered: string;
  body: Record<string, unknown>;
}

export const NOT_FOUND_MARK = "Mars colony";

function textOf(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    return content
      .map((p) =>
        typeof p === "object" && p
          ? String((p as { text?: unknown }).text ?? "")
          : "",
      )
      .join("");
  }
  return "";
}

const STOP = new Set([
  "the",
  "a",
  "an",
  "of",
  "to",
  "and",
  "is",
  "was",
  "what",
  "who",
  "did",
  "we",
  "do",
  "does",
  "about",
  "for",
  "in",
  "on",
  "that",
  "this",
  "it",
  "me",
  "my",
  "our",
  "us",
  "i",
  "you",
  "are",
  "or",
  "be",
  "by",
  "with",
]);

function words(s: string): string[] {
  return (s.toLowerCase().match(/[a-z0-9]+/g) ?? []).filter(
    (w) => w.length > 2 && !STOP.has(w),
  );
}

interface ParsedSource {
  label: string;
  text: string;
  /** The meeting title of the source line, "" when the line has none. */
  title: string;
}

/** Parse `[S1] ...` blocks from both the system prompt and user prompt. */
export function parseAllSources(text: string): ParsedSource[] {
  const out: ParsedSource[] = [];
  let cur: { label: string; title: string; lines: string[] } | null = null;
  const flush = () => {
    if (!cur) return;
    const joined = cur.lines.join(" ").replace(/\s+/g, " ").trim();
    if (joined) out.push({ label: cur.label, title: cur.title, text: joined });
    cur = null;
  };
  for (const line of text.split("\n")) {
    const start = /^(?:-\s+)?\[(S\d+)\]\s*(.*)$/.exec(line);
    if (start) {
      flush();
      const header = start[2] ?? "";
      const titleMatch = /"([^"]+)"/.exec(header);
      cur = {
        label: start[1] as string,
        title: titleMatch?.[1] ?? "",
        lines: [],
      };
      // Some headers are single-line (`[S1] 2026-10-12 · "Weekly sync"`): keep non-empty header text if no body follows
      if (!header.endsWith(":") && header.trim()) {
        cur.lines.push(header.trim());
      }
      continue;
    }
    if (
      /^(FULL TRANSCRIPT|RELEVANT|USER QUESTION|OPEN ITEMS|DECISIONS IN SCOPE|MEETINGS IN |FOLDERS:|RECENT MEETINGS|FREQUENT PARTICIPANTS|AVAILABLE WRITE|How to answer|Tools|MEETING CONTEXT):?/.test(
        line.trim(),
      )
    ) {
      flush();
      continue;
    }
    if (cur && line.trim()) {
      cur.lines.push(line.trim());
    }
  }
  flush();
  return out;
}

/** The `[S1] Title, 2026-10-12: text` lines of the SOURCES block. */
export function parseSources(user: string): ParsedSource[] {
  const block = /SOURCES:\n([\s\S]*?)(?:\n\n|$)/.exec(user)?.[1] ?? "";
  const out: ParsedSource[] = [];
  for (const line of block.split("\n")) {
    const m =
      /^\[(S\d+)\] (?:(.*?), )?\d{4}-\d{2}-\d{2}(?: \d{2}:\d{2})?: (.*)$/.exec(
        line,
      );
    if (m)
      out.push({
        label: m[1] as string,
        title: (m[2] as string | undefined) ?? "",
        text: m[3] as string,
      });
  }
  return out;
}

/** The text after "QUESTION:" of the answer prompt. */
function questionOf(user: string): string {
  return /QUESTION: ([\s\S]*)$/.exec(user)?.[1]?.trim() ?? user;
}

/**
 * The fake model. It looks at each request and answers by rule, so a run is
 * deterministic:
 * - native tool turn: search_chunks for most questions, list_action_items for
 *   "action items", list_decisions_questions for "decisions",
 *   get_meeting_summary when the question holds "owns" or "owner", a propose
 *   tool for a write question;
 * - chat_router: lookup, or write for "Mark ...";
 * - chat_slots: valid empty slots;
 * - chat_answer: one sentence, copied from the source that shares most words
 *   with the question, cited with its label. found=false for NOT_FOUND_MARK.
 */
export class FakeAskLlm {
  readonly requests: AskRequest[] = [];
  /** When true, a native tool turn gets a plain text answer (no tool call). */
  noNativeTools = false;
  /** Waits this long before each map and synthesis call (ms): the step text of a long turn (D20). */
  stepDelayMs = 0;
  /** Waits this long before each answer call (ms). It keeps a turn running. */
  answerDelayMs = 0;
  /**
   * When true, a synthesis answer cites one source of each meeting before it
   * takes a second source of the same meeting (D21: a research answer reads
   * several meetings).
   */
  spreadMeetings = false;
  /** Waits this long before each reflect call of the research loop (ms): the step text of a research turn (D21). */
  reflectDelayMs = 0;
  /**
   * The `next` word of each reflect call, in order (D21). The last word repeats.
   * A research turn with three leads needs "next_lead" twice before "stop".
   */
  reflectScript: string[] = ["stop"];
  /**
   * When true, the answer is "not found" unless a source shares at least two
   * words with the question. A source of another meeting then gives a real
   * not-found answer, which the search-wider spec (P2) needs.
   */
  requireOverlap = false;
  /** The model name of the last request. The reply names it, as a real server does. */
  private model = "fake-llm";
  private server: Server | undefined;
  private port = 0;
  private sockets = new Set<Socket>();

  get url(): string {
    return `http://127.0.0.1:${this.port}`;
  }

  async start(): Promise<void> {
    this.server = createServer((req, res) => void this.handle(req, res));
    this.server.on("connection", (socket) => {
      this.sockets.add(socket);
      socket.on("close", () => this.sockets.delete(socket));
    });
    await new Promise<void>((done) => {
      this.server?.listen(0, "127.0.0.1", () => {
        const address = this.server?.address();
        this.port = typeof address === "object" && address ? address.port : 0;
        done();
      });
    });
  }

  async stop(): Promise<void> {
    if (!this.server) return;
    for (const socket of this.sockets) socket.destroy();
    await new Promise<void>((done) => this.server?.close(() => done()));
    this.server = undefined;
  }

  /** Requests of one kind, oldest first. */
  ofKind(kind: AskRequest["kind"]): AskRequest[] {
    return this.requests.filter((r) => r.kind === kind);
  }

  private reply(
    res: ServerResponse,
    message: Record<string, unknown>,
    finish: string,
  ): void {
    if (res.destroyed || res.writableEnded) return;
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(
      JSON.stringify({
        id: "chatcmpl-fake",
        object: "chat.completion",
        created: 1,
        model: this.model,
        choices: [{ index: 0, message, finish_reason: finish }],
        usage: { prompt_tokens: 100, completion_tokens: 20, total_tokens: 120 },
      }),
    );
  }

  private text(res: ServerResponse, content: string): void {
    this.reply(res, { role: "assistant", content }, "stop");
  }

  private async streamTextReply(
    res: ServerResponse,
    content: string,
    delayMs: number,
  ): Promise<void> {
    if (res.destroyed || res.writableEnded) return;
    res.writeHead(200, {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
    });
    const sendChunk = (
      delta: Record<string, unknown>,
      finish: string | null,
    ) => {
      if (res.destroyed || res.writableEnded) return;
      res.write(
        `data: ${JSON.stringify({
          id: "chatcmpl-fake",
          object: "chat.completion.chunk",
          created: 1,
          model: this.model,
          choices: [{ index: 0, delta, finish_reason: finish }],
        })}\n\n`,
      );
    };
    sendChunk({ role: "assistant" }, null);
    const mid = Math.max(1, Math.floor(content.length / 2));
    const parts =
      content.length > 4
        ? [content.slice(0, mid), content.slice(mid)]
        : [content];
    sendChunk({ content: parts[0] }, null);
    if (delayMs > 0) {
      await new Promise((r) => setTimeout(r, delayMs));
    }
    if (res.destroyed || res.writableEnded) return;
    if (parts[1]) sendChunk({ content: parts[1] }, null);
    sendChunk({}, "stop");
    res.write("data: [DONE]\n\n");
    res.end();
  }

  private toolCall(res: ServerResponse, name: string, args: unknown): void {
    this.reply(
      res,
      {
        role: "assistant",
        content: null,
        tool_calls: [
          {
            id: "call_fake_1",
            type: "function",
            function: { name, arguments: JSON.stringify(args) },
          },
        ],
      },
      "tool_calls",
    );
  }

  private async handle(
    req: IncomingMessage,
    res: ServerResponse,
  ): Promise<void> {
    res.on("error", () => {});
    if (req.method !== "POST") {
      // The probe of POST /api/servers lists the models.
      const isStatus = req.url?.startsWith("/v1/models/status");
      res.writeHead(isStatus ? 404 : 200, {
        "Content-Type": "application/json",
      });
      res.end(isStatus ? "{}" : JSON.stringify({ data: [{ id: "fake-llm" }] }));
      return;
    }
    const chunks: Buffer[] = [];
    for await (const chunk of req) chunks.push(chunk as Buffer);
    const body = JSON.parse(Buffer.concat(chunks).toString("utf8")) as Record<
      string,
      unknown
    >;
    this.model = typeof body.model === "string" ? body.model : "fake-llm";
    const messages = (body.messages ?? []) as {
      role: string;
      content: unknown;
    }[];
    const system = messages
      .filter((m) => m.role === "system")
      .map((m) => textOf(m.content))
      .join("\n");
    const user = textOf(
      messages.filter((m) => m.role === "user").at(-1)?.content,
    );
    const tools = (
      (body.tools ?? []) as { function?: { name?: string } }[]
    ).map((t) => t.function?.name ?? "");
    const isConversational = system.includes("You are Openstyle Ask");
    const schema = (
      body.response_format as { json_schema?: { name?: string } } | undefined
    )?.json_schema?.name;
    const kind: AskRequest["kind"] = isConversational
      ? "conversational"
      : tools.length > 0
        ? "native"
        : schema === "chat_router" ||
            schema === "chat_slots" ||
            schema === "chat_answer" ||
            schema === "chat_synthesis" ||
            schema === "chat_map_notes" ||
            schema === "chat_reflect" ||
            schema === "chat_dig_item" ||
            schema === "chat_dig_meeting" ||
            schema === "chat_loop_answer"
          ? schema
          : "other";
    const record: AskRequest = {
      n: this.requests.length + 1,
      kind,
      system,
      user,
      tools,
      answered: "text",
      body,
    };
    this.requests.push(record);

    if (kind === "conversational") {
      const question =
        user.split("USER QUESTION:\n").pop()?.trim() ?? user.trim();
      const sources = parseAllSources(`${system}\n\n${user}`);
      let replyText = "";
      if (question.includes(NOT_FOUND_MARK) || sources.length === 0) {
        replyText = `The provided meetings don't mention "${NOT_FOUND_MARK}".`;
      } else if (
        /\bstory\b|\bmore details\b|\bsummariz/i.test(question) &&
        sources.length >= 2
      ) {
        const picked = this.spreadMeetings
          ? [
              sources[0] as ParsedSource,
              ...sources.slice(1).filter((s) => s.title !== sources[0]?.title),
            ].slice(0, 3)
          : sources.slice(0, 3);
        const snippet = (s: ParsedSource) => {
          const line = s.text
            .replace(/^(Overview|Key points|Decisions|Action items):?\s*/i, "")
            .slice(0, 140)
            .replace(/\s+\S*$/, "");
          return `${line} [${s.label}]`;
        };
        replyText = [
          `Here is an overview from your meetings [${picked[0]?.label}]:`,
          ...picked.map((s) => `- ${snippet(s)}`),
        ].join("\n");
      } else {
        const qw = new Set(words(question));
        let best = sources[0] as ParsedSource;
        let bestScore = -1;
        for (const s of sources) {
          const score = words(s.text).filter((w) => qw.has(w)).length;
          if (score > bestScore) {
            best = s;
            bestScore = score;
          }
        }
        const raw = best.text;
        const snippet =
          /\bdecid/i.test(question) && /Decisions:\s*([^\n]+)/i.test(raw)
            ? (/Decisions:\s*(?:-\s*)?([^.]+\.?)/i.exec(raw)?.[1] ?? raw)
            : /\bowns?\b|\bowner\b|\bcontract\b/i.test(question) &&
                /Action items:\s*([^\n]+)/i.test(raw)
              ? (/Action items:\s*(?:-\s*(?:\[(?:open|done)\]\s*)?)?([^(\n]+(?:\([^)]+\))?)/i.exec(
                  raw,
                )?.[1] ?? raw)
              : raw.slice(0, 240);
        replyText = `${snippet.trim()} [${best.label}]`;
      }

      if (body.stream === true) {
        await this.streamTextReply(res, replyText, this.answerDelayMs);
      } else {
        if (this.answerDelayMs > 0) {
          await new Promise((r) => setTimeout(r, this.answerDelayMs));
        }
        this.text(res, replyText);
      }
      return;
    }

    if (
      kind === "native" &&
      system.includes("Passages and items you receive have labels")
    ) {
      // A step of the tool loop (D22): the first step calls the tool that code
      // forces (one tool is active). A step that holds a tool result stops.
      const seen = messages.some((m) => m.role === "tool");
      // A slow step keeps the step text of the loop on the screen.
      if (this.reflectDelayMs > 0) {
        await new Promise((r) => setTimeout(r, this.reflectDelayMs));
      }
      if (seen) {
        record.answered = "text";
        this.text(res, "I have the facts.");
        return;
      }
      const name = tools.includes("search") ? "search" : "list_meetings";
      record.answered = name;
      this.toolCall(
        res,
        name,
        name === "search" ? { query: user.slice(0, 200) } : {},
      );
      return;
    }
    if (kind === "chat_loop_answer") {
      // The answer of the loop: one lead sentence, copied from the source that
      // shares most words with the question. It holds no cite: code attributes
      // the sentence to the source that shows it (D22, code-owned citations).
      const question = questionOf(user);
      const sources = parseSources(user);
      record.answered = "chat_loop_answer";
      if (this.answerDelayMs > 0) {
        await new Promise((r) => setTimeout(r, this.answerDelayMs));
      }
      if (sources.length === 0 || question.includes(NOT_FOUND_MARK)) {
        this.text(res, JSON.stringify({ lead: [], bullets: [] }));
        return;
      }
      const qw = new Set(words(question));
      let best = sources[0] as ParsedSource;
      let bestScore = -1;
      for (const s of sources) {
        const score = words(s.text).filter((w) => qw.has(w)).length;
        if (score > bestScore) {
          best = s;
          bestScore = score;
        }
      }
      let sentence = best.text
        .replace(/^\(speakers: [^)]*\) /, "")
        .replace(
          /^(Overview|Decision|Key points|Action item|Open question): /,
          "",
        );
      if (sentence.length > 280)
        sentence = sentence.slice(0, 280).replace(/\s+\S*$/, "");
      this.text(
        res,
        JSON.stringify({
          lead: [{ text: sentence }],
          bullets: [],
        }),
      );
      return;
    }
    if (kind === "native") {
      if (this.noNativeTools) {
        record.answered = "text";
        this.text(res, "I cannot call a tool.");
        return;
      }
      const q = user;
      if (/\bmark\b/i.test(q) && tools.includes("propose_action_item_change")) {
        record.answered = "propose_action_item_change";
        this.toolCall(res, "propose_action_item_change", {
          item: "A1",
          done: true,
        });
      } else if (
        /\baction items?\b/i.test(q) &&
        tools.includes("list_action_items")
      ) {
        // A list question (P2): the open action items of the scope.
        record.answered = "list_action_items";
        this.toolCall(res, "list_action_items", { status: "open" });
      } else if (
        /\bdecisions\b/i.test(q) &&
        tools.includes("list_decisions_questions")
      ) {
        record.answered = "list_decisions_questions";
        this.toolCall(res, "list_decisions_questions", { kind: "decision" });
      } else if (
        /\bowns?\b|\bowner\b/i.test(q) &&
        tools.includes("get_meeting_summary")
      ) {
        record.answered = "get_meeting_summary";
        this.toolCall(res, "get_meeting_summary", { meeting: "M1" });
      } else {
        record.answered = "search_chunks";
        this.toolCall(res, "search_chunks", { query: q.slice(0, 200) });
      }
      return;
    }
    if (kind === "chat_router") {
      const q = user.replace(/^[\s\S]*Question: /, "");
      const intent = /\bmark\b/i.test(q) ? "write" : "lookup";
      record.answered = "chat_router";
      this.text(res, JSON.stringify({ intent }));
      return;
    }
    if (kind === "chat_slots") {
      record.answered = "chat_slots";
      this.text(
        res,
        JSON.stringify(
          /\bmark\b/i.test(user)
            ? {
                change: "action_item",
                item: "none",
                meeting: "none",
                folder: "none",
                person: "none",
                tag: null,
              }
            : { query: user.replace(/^[\s\S]*Question: /, "").slice(0, 200) },
        ),
      );
      return;
    }
    if (kind === "chat_answer") {
      const question = questionOf(user);
      const sources = parseSources(user);
      record.answered = "chat_answer";
      if (this.answerDelayMs > 0) {
        await new Promise((r) => setTimeout(r, this.answerDelayMs));
      }
      if (question.includes(NOT_FOUND_MARK) || sources.length === 0) {
        this.text(res, JSON.stringify({ found: false, sentences: [] }));
        return;
      }
      if (this.requireOverlap) {
        const qwords = new Set(words(question));
        const enough = sources.some(
          (s) => words(s.text).filter((w) => qwords.has(w)).length >= 2,
        );
        if (!enough) {
          this.text(res, JSON.stringify({ found: false, sentences: [] }));
          return;
        }
      }
      const qw = new Set(words(question));
      let best = sources[0] as ParsedSource;
      let bestScore = -1;
      for (const s of sources) {
        // "decide" in the question points at a Decision line (stem match).
        const decisionBonus =
          /\bdecid/i.test(question) && s.text.startsWith("Decision:") ? 3 : 0;
        const score =
          words(s.text).filter((w) => qw.has(w)).length +
          decisionBonus +
          // "owns" or "task" in the question points at an Action item line.
          (/\bowns?\b|\btask\b/i.test(question) &&
          s.text.startsWith("Action item:")
            ? 3
            : 0);
        if (score > bestScore) {
          best = s;
          bestScore = score;
        }
      }
      let sentence = best.text.replace(
        /^(Overview|Decision|Key points|Action item|Open question): /,
        "",
      );
      if (sentence.length > 300)
        sentence = sentence.slice(0, 300).replace(/\s+\S*$/, "");
      this.text(
        res,
        JSON.stringify({
          found: true,
          sentences: [{ text: sentence, cites: [best.label] }],
        }),
      );
      return;
    }
    if (kind === "chat_reflect") {
      record.answered = "chat_reflect";
      if (this.reflectDelayMs > 0) {
        await new Promise((r) => setTimeout(r, this.reflectDelayMs));
      }
      const n = this.ofKind("chat_reflect").length - 1;
      const next =
        this.reflectScript[Math.min(n, this.reflectScript.length - 1)] ??
        "stop";
      this.text(res, JSON.stringify({ next, query: "" }));
      return;
    }
    if (kind === "chat_dig_item" || kind === "chat_dig_meeting") {
      // A worker of the research graph (11.9.16): the record is the first
      // sentence of the first source it was given, so code can check it.
      record.answered = kind;
      if (this.reflectDelayMs > 0) {
        await new Promise((r) => setTimeout(r, this.reflectDelayMs));
      }
      const first = [
        ...user.matchAll(/^\[(S\d+)\] [^:]*?\d{4}-\d{2}-\d{2}\): (.*)$/gm),
      ][0];
      const text = (first?.[2] ?? "").split(/(?<=[.!?])\s+/)[0] ?? "";
      const label = first?.[1] ?? "";
      this.text(
        res,
        JSON.stringify(
          kind === "chat_dig_item"
            ? { reasons: [{ reason: text, source: label, quote: text }] }
            : { who: "", what: text, why: "", source: label, quote: text },
        ),
      );
      return;
    }
    if (kind === "chat_map_notes") {
      // The map step of a big scope (D20): one short note for each source,
      // with its label. The note is the first sentence of the source.
      record.answered = "chat_map_notes";
      if (this.stepDelayMs > 0) {
        await new Promise((r) => setTimeout(r, this.stepDelayMs));
      }
      const notes = [
        ...user.matchAll(/^\[(S\d+)\] [^:]*?\d{4}-\d{2}-\d{2}: (.*)$/gm),
      ].map((m) => ({
        label: m[1] as string,
        note: (m[2] as string).split(". ")[0]?.slice(0, 140) ?? "",
      }));
      this.text(res, JSON.stringify({ notes }));
      return;
    }
    if (kind === "chat_synthesis") {
      // A broad question: a lead sentence from the first source and one bullet
      // for each of the next three sources, each cited with its own label.
      record.answered = "chat_synthesis";
      if (this.stepDelayMs > 0) {
        await new Promise((r) => setTimeout(r, this.stepDelayMs));
      }
      const sources = parseSources(user);
      const clean = (t: string) => {
        const body = t.replace(
          /^(Overview|Decision|Key points|Action item|Open question): /,
          "",
        );
        return body.length > 240
          ? body.slice(0, 240).replace(/\s+\S*$/, "")
          : body;
      };
      const [first, ...rest] = sources;
      if (!first) {
        this.text(res, JSON.stringify({ lead: [], bullets: [] }));
        return;
      }
      const picks = this.spreadMeetings
        ? [
            ...rest.filter(
              (s, i) =>
                s.title !== first.title &&
                rest.findIndex((x) => x.title === s.title) === i,
            ),
            ...rest,
          ].slice(0, 3)
        : rest.slice(0, 3);
      // The schema asks for 2 bullets at least: repeat the first source when needed.
      while (picks.length < 2) picks.push(first);
      this.text(
        res,
        JSON.stringify({
          lead: [{ text: clean(first.text), cites: [first.label] }],
          bullets: picks.map((p) => ({
            text: clean(p.text),
            cites: [p.label],
          })),
        }),
      );
      return;
    }
    // Anything else: a harmless empty object.
    this.text(res, "{}");
  }
}

export const LONG_FOLDER_ID = "ask-folder-long";
export const LONG_FOLDER_NAME = "Long program";
export const TWIN_FOLDER_ID = "ask-folder-harbor-crane";
export const TWIN_FOLDER_NAME = "Harbor crane";
/** Meetings of the big folder. Each summary is long, so the full digest does not fit the budget. */
export const LONG_MEETINGS = 30;

/**
 * Clarify and map-reduce data (D20). A second folder whose name shares the word
 * "Harbor" with "Harbor pricing", and a folder of 30 meetings with long
 * summaries. Call it after `seedAskMeetings(dir, { extra: true })`.
 */
export function seedClarifyExtras(userDataDir: string): void {
  const db = new DatabaseSync(join(userDataDir, "freestyle.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    const now = Date.now();
    const folder = db.prepare(
      `INSERT INTO meeting_folders (id, name, description, created_at, updated_at)
       VALUES (?, ?, NULL, ?, ?)`,
    );
    folder.run(TWIN_FOLDER_ID, TWIN_FOLDER_NAME, now, now);
    folder.run(LONG_FOLDER_ID, LONG_FOLDER_NAME, now, now);
    const meeting = db.prepare(
      `INSERT INTO meetings
         (id, title, started_at, ended_at, duration_ms, status, audio_dir,
          stt_provider, stt_model, language, folder_id, created_at)
       VALUES (?, ?, ?, ?, 600000, 'summarized', NULL, 'local-mlx', 'fake-stt',
               'en', ?, ?)`,
    );
    const summary = db.prepare(
      `INSERT INTO meeting_summaries
         (meeting_id, markdown, llm_provider, llm_model, created_at, summary_json)
       VALUES (?, NULL, 'server', 'fake-llm', ?, ?)`,
    );
    const add = (
      id: string,
      title: string,
      at: number,
      folderId: string,
      n: number,
    ) => {
      meeting.run(id, title, at, at + 600_000, folderId, at);
      const filler =
        "The group went through the schedule, the staffing, the vendor list and the risk log in detail. ";
      summary.run(
        id,
        now,
        JSON.stringify({
          overview: `Step ${n} of the long program covered the Quartz${n} milestone. ${filler.repeat(3)}`,
          keyPoints: [
            `The Quartz${n} budget is ${2000 + n} dollars. ${filler.repeat(2)}`,
            `Person${n} owns the Quartz${n} delivery. ${filler.repeat(2)}`,
          ],
          decisions: [`Ship Quartz${n} in week ${n}.`],
          actionItems: [],
          openQuestions: [],
        }),
      );
    };
    add("ask-m-twin", "Crane yard visit", BASE + 3 * DAY, TWIN_FOLDER_ID, 0);
    for (let i = 1; i <= LONG_MEETINGS; i++) {
      add(
        `ask-m-long-${i}`,
        `Program step ${i}`,
        BASE + (20 + i) * DAY,
        LONG_FOLDER_ID,
        i,
      );
    }
  } finally {
    db.close();
  }
}

export const BACKLOG_FOLDER_ID = "ask-folder-backlog";
export const BACKLOG_FOLDER_NAME = "Backlog sweep";
/** Open action items of the backlog folder: more than a short list shows. */
export const BACKLOG_ITEMS = 26;
/** 26 tasks with different words (equal wording would merge them into one item). */
export const BACKLOG_TASKS = [
  "Renew the harbor insurance policy",
  "Repaint the loading dock lines",
  "Order spare crane cables",
  "Replace the broken gate sensor",
  "Update the visitor badge printer",
  "Audit the fuel storage permits",
  "Train the night shift on forklifts",
  "Fix the leaking cold room door",
  "Negotiate the pallet supplier contract",
  "Migrate the shipping labels to the new template",
  "Survey the east warehouse lighting",
  "Schedule the fire drill with the city",
  "Draft the winter staffing plan",
  "Test the backup generator under load",
  "Install cameras at the south fence",
  "Review the customs broker invoices",
  "Clean the drainage near building four",
  "Calibrate the weighbridge scale",
  "Book the annual safety inspection",
  "Archive the old delivery manifests",
  "Replace the dock leveler hydraulics",
  "Publish the driver parking rules",
  "Refresh the first aid stations",
  "Label the hazardous goods shelves",
  "Plan the yard resurfacing work",
  "Count the returnable crates",
] as const;

/**
 * A folder with many open items (11.9.16): 5 meetings, 26 distinct action
 * items (the first 4 are raised again in a later meeting) and 3 open
 * questions. The research list shows 8 actions and up to 4 questions, ranked
 * by how often they were raised, then by recency.
 */
export function seedBacklog(userDataDir: string): void {
  const db = new DatabaseSync(join(userDataDir, "freestyle.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    const now = Date.now();
    db.prepare(
      `INSERT INTO meeting_folders (id, name, description, created_at, updated_at)
       VALUES (?, ?, NULL, ?, ?)`,
    ).run(BACKLOG_FOLDER_ID, BACKLOG_FOLDER_NAME, now, now);
    const meeting = db.prepare(
      `INSERT INTO meetings
         (id, title, started_at, ended_at, duration_ms, status, audio_dir,
          stt_provider, stt_model, language, folder_id, created_at)
       VALUES (?, ?, ?, ?, 600000, 'summarized', NULL, 'local-mlx', 'fake-stt',
               'en', ?, ?)`,
    );
    const summary = db.prepare(
      `INSERT INTO meeting_summaries
         (meeting_id, markdown, llm_provider, llm_model, created_at, summary_json)
       VALUES (?, NULL, 'server', 'fake-llm', ?, ?)`,
    );
    const tasks = [...BACKLOG_TASKS];
    for (let m = 0; m < 5; m++) {
      const id = `ask-m-backlog-${m + 1}`;
      const at = BASE + (40 + m * 7) * DAY;
      meeting.run(
        id,
        `Backlog review ${m + 1}`,
        at,
        at + 600_000,
        BACKLOG_FOLDER_ID,
        at,
      );
      // Meeting 1 holds tasks a to f, meeting 2 g to l, and so on; tasks a to d come back in meeting 5.
      const own = tasks.slice(m * 6, m * 6 + 6);
      const again = m === 4 ? tasks.slice(0, 4) : [];
      summary.run(
        id,
        now,
        JSON.stringify({
          overview: `Review ${m + 1} of the backlog sweep.`,
          keyPoints: [`The backlog has many open tasks after review ${m + 1}.`],
          decisions: [],
          actionItems: [...own, ...again].map((task) => ({
            task,
            owner: "Dana Whitfield",
            due: null,
          })),
          openQuestions:
            m < 3 ? [`Who signs off the backlog scope ${m + 1}?`] : [],
        }),
      );
    }
  } finally {
    db.close();
  }
}
