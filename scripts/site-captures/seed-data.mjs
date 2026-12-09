// Fictional demo rows for the site captures. No route creates history rows or
// a summarized meeting, so they go straight into the isolated SQLite DB
// (columns: apps/server/src/lib/schema.ts). Call after the server has made
// the schema (health is up).
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

// `diff` is a dependency of apps/server, not of the repo root.
const REPO = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const { diffWords } = createRequire(join(REPO, "apps/server/package.json"))(
  "diff",
);

const MIN = 60 * 1000;

// The default setup of a new install: the built-in Qwen3-ASR model for voice
// and the built-in Gemma 4 E2B model for cleanup (both local MLX). The ids
// are the model_configs ids that the server writes to history on a real
// dictation (transcription-pipeline.ts, post-process.ts).
const VOICE = ["local-mlx", "local-mlx/qwen3-0.6b-8bit"];
const LLM = ["local-mlx-llm", "local-mlx-llm/gemma-4-e2b-qat-4bit"];

// [raw, cleaned, [voice provider, voice model], [llm provider, llm model],
//  duration ms, audio ms, cost usd, created_at SQL]
const HISTORY = [
  [
    "um so the deploy went fine but uh the login page is slow on safari",
    "The deploy went fine, but the login page is slow on Safari.",
    VOICE,
    LLM,
    3200,
    2900,
    0,
    "datetime('now', '-2 hours')",
  ],
  [
    "hey can you send the invoice to accounting by end of day thanks",
    "Hey, can you send the invoice to Accounting by end of day? Thanks.",
    VOICE,
    ["groq", "groq/llama-3.3-70b-versatile"],
    2600,
    2400,
    0.0003,
    "datetime('now', '-5 hours')",
  ],
  [
    "heads up the staging api is throwing 500s on upload again can someone take a look",
    "Heads up: the staging API is throwing 500s on upload again. Can someone take a look?",
    VOICE,
    LLM,
    4800,
    4500,
    0,
    "datetime('now', '-1 day')",
  ],
  [
    "remember to rotate the api keys and update the env file on both boxes",
    "Remember to rotate the API keys and update the .env file on both boxes.",
    VOICE,
    LLM,
    3900,
    3600,
    0,
    "datetime('now', '-1 day', '-3 hours')",
  ],
  [
    "fix clamp the waveform buffer so long recordings do not crash the pill",
    "fix: clamp the waveform buffer so long recordings do not crash the pill",
    VOICE,
    LLM,
    2900,
    2700,
    0,
    "datetime('now', '-2 days')",
  ],
  [
    "então amanhã a gente revisa o contrato",
    "Amanhã a gente revisa o contrato.",
    VOICE,
    LLM,
    1800,
    1600,
    0,
    "datetime('now', '-2 days', '-5 hours')",
  ],
];

const MEETING_ID = "meet_demo_product_sync";
const MEETING_TITLE = "Weekly product sync";
const MEETING_MS = 32 * MIN;

// [source, speaker label (null = Me), text]. Spread evenly over 32 minutes.
const LINES = [
  [
    "mic",
    null,
    "Thanks for joining. Three things today: onboarding, the Safari bug and the release date.",
  ],
  [
    "system",
    "1",
    "Onboarding first. Drop-off at the model download step is still around forty percent.",
  ],
  [
    "system",
    "2",
    "We could start with the small model and offer the larger one later, in the background.",
  ],
  ["mic", null, "I like that. Alex, can you size the change?"],
  [
    "system",
    "1",
    "Two days, mostly the progress UI. I will have it ready for review on Thursday.",
  ],
  ["mic", null, "Good. Next, the Safari login bug. Sam, where are we?"],
  [
    "system",
    "2",
    "I can reproduce it. The session cookie is rejected when the page loads inside a redirect.",
  ],
  [
    "system",
    "2",
    "The fix is small, but it touches the auth flow, so I want a second reviewer.",
  ],
  [
    "mic",
    null,
    "Alex will review it. Please ship it behind a flag first, then we turn it on for everyone.",
  ],
  [
    "system",
    "1",
    "Fine by me. On the release date, QA needs three full days after the code freeze.",
  ],
  [
    "mic",
    null,
    "Then freeze is next Monday and we release on Thursday the fourteenth.",
  ],
  [
    "system",
    "2",
    "That works if the onboarding change lands by Friday. Otherwise it slips a week.",
  ],
  ["system", "1", "I will post the plan in the channel after this call."],
];

const SUMMARY = [
  "## Decisions",
  "- Start onboarding with the small model and download the larger one in the background.",
  "- Ship the Safari login fix behind a flag, reviewed by a second engineer.",
  "- Code freeze is next Monday and the release is Thursday the 14th.",
  "",
  "## Action items",
  "- Alex: build the new onboarding download flow, ready for review Thursday.",
  "- Sam: fix the Safari session cookie bug behind a flag.",
  "- Alex: post the release plan in the team channel after the call.",
].join("\n");

// Older dictations, so the stats and the daily activity grid look like
// weeks of real use. [raw, cleaned, audio ms]
const OLDER = [
  [
    "Can you push the release notes to the shared drive before lunch",
    "Can you push the release notes to the shared drive before lunch?",
    3400,
  ],
  [
    "Let's move the standup to ten thirty tomorrow.",
    "Let's move the standup to 10:30 tomorrow.",
    2300,
  ],
  [
    "The build is green again. Thanks for the quick fix.",
    "The build is green again. Thanks for the quick fix.",
    2600,
  ],
  [
    "Note to self: check the retry logic in the upload worker.",
    "Note to self: check the retry logic in the upload worker.",
    2900,
  ],
  [
    "The customer wants the export in csv, not in Excel.",
    "The customer wants the export in CSV, not in Excel.",
    2800,
  ],
  [
    "Please add the design review to Thursdays agenda.",
    "Please add the design review to Thursday's agenda.",
    2400,
  ],
  [
    "I think we should cache the user settings on the client side.",
    "I think we should cache the user settings on the client side.",
    3100,
  ],
  [
    "Reminder: the vendor contract renews at the end of the month.",
    "Reminder: the vendor contract renews at the end of the month.",
    3000,
  ],
  [
    "Hey Sam, can you review my pull request when you have a minute?",
    "Hey Sam, can you review my pull request when you have a minute?",
    3300,
  ],
  [
    "The dashboard numbers look off for last week. Can you double check?",
    "The dashboard numbers look off for last week. Can you double-check?",
    3600,
  ],
];

// Same count as countFixes in apps/server/src/lib/fixes.ts: the words that
// cleanup changed, from a word diff of the raw and the cleaned text.
function countFixes(raw, cleaned) {
  if (!cleaned || cleaned === raw) return 0;
  const words = (t) => (t.trim() ? t.trim().split(/\s+/).length : 0);
  const parts = diffWords(raw, cleaned);
  let fixes = 0;
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i];
    if (part.removed) {
      const next = parts[i + 1];
      if (next?.added) {
        fixes += Math.max(words(part.value), words(next.value));
        i++;
      } else {
        fixes += words(part.value);
      }
    } else if (part.added) {
      fixes += words(part.value);
    }
  }
  return fixes;
}

function seedHistory(db) {
  const insert = (at) =>
    db.prepare(
      `INSERT INTO transcription_history
         (raw_text, cleaned_text, voice_provider, voice_model, llm_provider,
          llm_model, duration_ms, audio_duration_ms, input_tokens,
          output_tokens, cost_usd, fixes_count, language, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, 120, 24, ?, ?, ?, ${at})`,
    );
  for (const [
    raw,
    cleaned,
    [vp, vm],
    [lp, lm],
    dur,
    adur,
    cost,
    at,
  ] of HISTORY) {
    const lang = raw.includes("amanhã") ? "pt" : "en";
    insert(at).run(
      raw,
      cleaned,
      vp,
      vm,
      lp,
      lm,
      dur,
      adur,
      cost,
      countFixes(raw, cleaned),
      lang,
    );
  }

  // 3 to 63 days ago: 2 to 6 rows on most weekdays, a quiet day now and
  // then, and few rows on weekends. A fixed seed keeps runs the same.
  let seed = 7;
  const rand = () => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed / 2147483648;
  };
  const older = db.prepare(
    `INSERT INTO transcription_history
       (raw_text, cleaned_text, voice_provider, voice_model, llm_provider,
        llm_model, duration_ms, audio_duration_ms, input_tokens,
        output_tokens, cost_usd, fixes_count, language, created_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, 120, 24, 0, ?, 'en',
             datetime('now', 'start of day', ?, ?))`,
  );
  for (let day = 3; day <= 63; day++) {
    const weekday = new Date(Date.now() - day * 24 * 60 * MIN).getDay();
    const weekend = weekday === 0 || weekday === 6;
    const r = rand();
    const count = weekend
      ? r < 0.7
        ? 0
        : 1
      : r < 0.1
        ? 0
        : 2 + Math.floor(rand() * 5);
    for (let k = 0; k < count; k++) {
      const [raw, cleaned, adur] = OLDER[Math.floor(rand() * OLDER.length)];
      // 11:00 to 20:00 UTC: a working day in the Americas.
      const minutes = 11 * 60 + Math.floor(rand() * 9 * 60);
      older.run(
        raw,
        cleaned,
        VOICE[0],
        VOICE[1],
        LLM[0],
        LLM[1],
        adur + 300,
        adur,
        countFixes(raw, cleaned),
        `-${day} days`,
        `+${minutes} minutes`,
      );
    }
  }
}

// Meeting folders and tags (columns: meeting_folders, tags, meeting_tags).
const FOLDERS = [
  ["folder_product", "Product team", "Weekly syncs and planning."],
  ["folder_customers", "Customer calls", "Calls with pilot customers."],
  ["folder_hiring", "Hiring", null],
];
const TAGS = ["release", "onboarding", "safari", "qa"];

// Two short meetings, so the other folders are not empty.
// [id, title, folder id, hours ago, minutes, context, lines]
const OTHER_MEETINGS = [
  [
    "meet_demo_pilot_call",
    "Pilot check-in with Northwind",
    "folder_customers",
    50,
    24,
    "Monthly call with the pilot customer.",
    [
      [
        "mic",
        null,
        "Thanks for the time. How did the first month go for your team?",
      ],
      [
        "system",
        "1",
        "Mostly well. Two people still type their notes after each call.",
      ],
      [
        "system",
        "1",
        "We would like the summaries to go straight into our wiki.",
      ],
      ["mic", null, "Noted. We will look at an export to Markdown first."],
    ],
  ],
  [
    "meet_demo_interview",
    "Interview debrief: frontend role",
    "folder_hiring",
    74,
    18,
    "Debrief after the second interview round.",
    [
      ["mic", null, "Let us go around. Strong points first, then concerns."],
      [
        "system",
        "1",
        "Clear thinking on state management and good questions about testing.",
      ],
      [
        "system",
        "2",
        "I agree. The take-home was clean, but light on accessibility.",
      ],
      [
        "mic",
        null,
        "Then we move to the final round and ask about accessibility there.",
      ],
    ],
  ],
];

function insertMeeting(db, m) {
  db.prepare(
    `INSERT INTO meetings
       (id, title, started_at, ended_at, duration_ms, status, audio_dir,
        stt_provider, stt_model, language, context, folder_id, created_at)
     VALUES (?, ?, ?, ?, ?, 'summarized', NULL, ?, ?, 'en', ?, ?, ?)`,
  ).run(
    m.id,
    m.title,
    m.startedAt,
    m.startedAt + m.durationMs,
    m.durationMs,
    VOICE[0],
    VOICE[1],
    m.context,
    m.folderId,
    m.startedAt,
  );

  const seg = db.prepare(
    `INSERT INTO meeting_segments
       (id, meeting_id, source, idx, start_ms, end_ms, text, status,
        speaker_label)
     VALUES (?, ?, ?, ?, ?, ?, ?, 'ok', ?)`,
  );
  const step = Math.floor(m.durationMs / m.lines.length);
  m.lines.forEach(([source, speaker, text], i) => {
    const start = i * step + 2000;
    seg.run(
      `${m.id}-seg-${i}`,
      m.id,
      source,
      i,
      start,
      start + step - 4000,
      text,
      speaker,
    );
  });

  db.prepare(
    `INSERT INTO meeting_summaries
       (meeting_id, markdown, llm_provider, llm_model, input_tokens,
        output_tokens, cost_usd, created_at)
     VALUES (?, ?, ?, ?, 1840, 320, 0, ?)`,
  ).run(m.id, m.summary, LLM[0], LLM[1], m.startedAt + m.durationMs + 45000);
}

function seedMeetings(db) {
  const now = Date.now();
  const folder = db.prepare(
    `INSERT INTO meeting_folders (id, name, description, created_at, updated_at)
     VALUES (?, ?, ?, ?, ?)`,
  );
  for (const [id, name, description] of FOLDERS) {
    folder.run(id, name, description, now - 30 * 24 * 60 * MIN, now);
  }

  const startedAt = now - 26 * 60 * MIN;
  insertMeeting(db, {
    id: MEETING_ID,
    title: MEETING_TITLE,
    folderId: "folder_product",
    startedAt,
    durationMs: MEETING_MS,
    context: "Weekly sync of the product team.",
    lines: LINES,
    summary: SUMMARY,
  });
  for (const [
    id,
    title,
    folderId,
    hoursAgo,
    minutes,
    context,
    lines,
  ] of OTHER_MEETINGS) {
    insertMeeting(db, {
      id,
      title,
      folderId,
      startedAt: now - hoursAgo * 60 * MIN,
      durationMs: minutes * MIN,
      context,
      lines,
      summary: `## Summary\n- ${lines[1][2]}\n- ${lines.at(-1)[2]}`,
    });
  }

  const tag = db.prepare(
    "INSERT INTO tags (id, name, created_at) VALUES (?, ?, ?)",
  );
  const link = db.prepare(
    `INSERT INTO meeting_tags (meeting_id, tag_id, source, created_at)
     VALUES (?, ?, ?, ?)`,
  );
  TAGS.forEach((name, i) => {
    tag.run(`tag_${name}`, name, now);
    link.run(MEETING_ID, `tag_${name}`, i < 2 ? "llm" : "user", now);
  });
  link.run("meet_demo_pilot_call", "tag_onboarding", "llm", now);

  const speaker = db.prepare(
    `INSERT INTO meeting_speakers
       (meeting_id, speaker_label, display_name, suggested_name,
        suggested_evidence, merged_into, updated_at)
     VALUES (?, ?, ?, NULL, NULL, NULL, ?)`,
  );
  speaker.run(MEETING_ID, "1", "Alex", startedAt + MEETING_MS);
  speaker.run(MEETING_ID, "2", "Sam", startedAt + MEETING_MS);
}

// Hide the first-run tutorial card and the one-time Enhance dialog, as on a
// Mac that has used the app for some weeks. Advanced mode shows Models in
// the sidebar. AI cleanup is on.
function seedSettings(db) {
  db.prepare(
    "INSERT OR IGNORE INTO dismissed_notifications (key) VALUES ('today.tutorial_hero')",
  ).run();
  db.prepare(
    `INSERT INTO settings (key, value) VALUES ('meeting_enhance_prompt_seen', 'true')
     ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
  ).run();
  for (const key of ["advanced_mode", "llm_cleanup", "meeting_chat_enabled"]) {
    db.prepare(
      `INSERT INTO settings (key, value) VALUES (?, 'true')
       ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
    ).run(key);
  }
}

function seedAskThreads(db) {
  const now = Date.now();
  const meetingStartedAt = now - 26 * 60 * MIN;
  const insertThread = db.prepare(
    `INSERT INTO chat_threads (id, meeting_id, folder_id, title, created_at, updated_at)
     VALUES (?, NULL, NULL, ?, ?, ?)`,
  );
  const insertMsg = db.prepare(
    `INSERT INTO chat_messages
       (thread_id, role, content, blocks_json, cites_json, trace_json,
        run_id, model_id, provider, ms, created_at)
     VALUES (?, ?, ?, ?, ?, NULL, NULL, ?, ?, ?, ?)`,
  );

  // Thread 1 (newest, shown first on the Ask page).
  const t1 = "thread_demo_release";
  insertThread.run(
    t1,
    "Release date & onboarding plan",
    now - 40 * MIN,
    now - 38 * MIN,
  );
  insertMsg.run(
    t1,
    "user",
    "What did we decide about the release date and onboarding?",
    null,
    null,
    null,
    null,
    null,
    now - 40 * MIN,
  );
  const a1Text = [
    "From **Weekly product sync**, the team aligned on two decisions:",
    "",
    "- **Release schedule:** Code freeze is next Monday and the release ships **Thursday the 14th**, giving QA three full days [S1].",
    "- **Onboarding flow:** Start new installs with the small model first and offer the larger model later in the background to reduce the 40% download drop-off [S2].",
  ].join("\n");
  const a1Cites = [
    {
      label: "S1",
      kind: "transcript",
      meeting_id: MEETING_ID,
      title: MEETING_TITLE,
      started_at: meetingStartedAt,
      start_ms: 1478000,
      item_id: null,
      text: "Then freeze is next Monday and we release on Thursday the fourteenth.",
    },
    {
      label: "S2",
      kind: "summary",
      meeting_id: MEETING_ID,
      title: MEETING_TITLE,
      started_at: meetingStartedAt,
      start_ms: null,
      item_id: null,
      text: "Start onboarding with the small model and download the larger one in the background.",
    },
  ];
  insertMsg.run(
    t1,
    "assistant",
    a1Text,
    JSON.stringify([{ kind: "markdown", text: a1Text, cites: ["S1", "S2"] }]),
    JSON.stringify(a1Cites),
    LLM[1],
    LLM[0],
    3400,
    now - 39 * MIN,
  );

  insertMsg.run(
    t1,
    "user",
    "Who owns the Safari login fix?",
    null,
    null,
    null,
    null,
    null,
    now - 38 * MIN - 30_000,
  );
  const a2Text =
    "**Sam** owns the Safari session-cookie fix [S1]. **Alex** will review it and the team will ship it behind a feature flag first [S2].";
  const a2Cites = [
    {
      label: "S1",
      kind: "transcript",
      meeting_id: MEETING_ID,
      title: MEETING_TITLE,
      started_at: meetingStartedAt,
      start_ms: 888000,
      item_id: null,
      text: "I can reproduce it. The session cookie is rejected when the page loads inside a redirect.",
    },
    {
      label: "S2",
      kind: "transcript",
      meeting_id: MEETING_ID,
      title: MEETING_TITLE,
      started_at: meetingStartedAt,
      start_ms: 1183000,
      item_id: null,
      text: "Alex will review it. Please ship it behind a flag first, then we turn it on for everyone.",
    },
  ];
  insertMsg.run(
    t1,
    "assistant",
    a2Text,
    JSON.stringify([{ kind: "markdown", text: a2Text, cites: ["S1", "S2"] }]),
    JSON.stringify(a2Cites),
    LLM[1],
    LLM[0],
    2100,
    now - 38 * MIN,
  );

  // Thread 2 (populates the thread list sidebar).
  const t2 = "thread_demo_pilot";
  insertThread.run(
    t2,
    "Pilot feedback from Northwind",
    now - 6 * 60 * MIN,
    now - 6 * 60 * MIN,
  );
  insertMsg.run(
    t2,
    "user",
    "What did Northwind ask for in the pilot check-in?",
    null,
    null,
    null,
    null,
    null,
    now - 6 * 60 * MIN,
  );
  const t2Text =
    "Northwind asked for meeting summaries to export straight into their team wiki; Markdown export is first [S1].";
  insertMsg.run(
    t2,
    "assistant",
    t2Text,
    JSON.stringify([{ kind: "markdown", text: t2Text, cites: ["S1"] }]),
    JSON.stringify([
      {
        label: "S1",
        kind: "transcript",
        meeting_id: "meet_demo_pilot_call",
        title: "Pilot check-in with Northwind",
        started_at: now - 50 * 60 * MIN,
        start_ms: 722000,
        item_id: null,
        text: "We would like the summaries to go straight into our wiki.",
      },
    ]),
    LLM[1],
    LLM[0],
    1900,
    now - 6 * 60 * MIN + 5000,
  );
}

export function seedDatabase(dbPath) {
  const db = new DatabaseSync(dbPath);
  try {
    seedHistory(db);
    seedMeetings(db);
    seedSettings(db);
    seedAskThreads(db);
  } finally {
    db.close();
  }
}
