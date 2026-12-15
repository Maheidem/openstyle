import { DatabaseSync } from "node:sqlite";
import { SETTINGS_KEYS } from "@openstyle/validations";
import { describe, expect, it } from "vitest";
import { parseDiarizerStdout } from "../src/lib/meetings/diarize.js";
import {
  markSpeakersAsNoise,
  unassignSpeakerMatch,
  wavPcm16Rms,
} from "../src/lib/meetings/people-insights.js";
import {
  cosineSimilarity,
  decodeEmbedding,
  encodeEmbedding,
  enrollSpeakerVoiceprint,
  enrollSpeakerVoiceprintDetailed,
  hungarianMaxAssignment,
  isGenericRoleLabel,
  matchCalendarOneOnOne,
  matchVoiceprints,
  mergeEmbeddings,
  mergeVoiceprints,
  normalizeEmbedding,
  rebuildVoiceprintFromConfirmedMeetings,
  runAutoSpeakerId,
  saveMeetingSpeakerEmbeddings,
} from "../src/lib/meetings/speaker-auto-id.js";
import { patchMeetingSpeaker } from "../src/lib/meetings/speaker-names.js";
import { selectCandidates } from "../src/lib/meetings/workflow/nodes/identify-speakers.js";
import {
  looksSelfIdentifying,
  verifyEvidence,
} from "../src/lib/meetings/workflow/nodes/verify-evidence.js";
import { buildIdentifySystemPrompt } from "../src/lib/meetings/workflow/prompts.js";
import type { PreparedMeeting } from "../src/lib/meetings/workflow/types.js";
import { initSchema } from "../src/lib/schema.js";

function makeVec(seed: number, dim = 256): Float32Array {
  const arr = new Array<number>(dim);
  let x = seed;
  for (let i = 0; i < dim; i += 1) {
    x = (x * 1664525 + 1013904223) % 4294967296;
    arr[i] = x / 2147483648 - 1;
  }
  return normalizeEmbedding(arr) as Float32Array;
}

function perturbVec(
  base: Float32Array,
  noise: Float32Array,
  alpha: number,
): Float32Array {
  const arr = new Array<number>(base.length);
  for (let i = 0; i < base.length; i += 1) {
    arr[i] = base[i] * (1 - alpha) + noise[i] * alpha;
  }
  return normalizeEmbedding(arr) as Float32Array;
}

function makeDb(): DatabaseSync {
  const db = new DatabaseSync(":memory:");
  initSchema(db);
  return db;
}

describe("parseDiarizerStdout", () => {
  it("accepts both legacy bare arrays and --with-embeddings objects", () => {
    const legacy = parseDiarizerStdout(
      JSON.stringify([
        {
          speakerId: "S1",
          startTimeSeconds: 0,
          endTimeSeconds: 4.5,
          qualityScore: 0.9,
        },
      ]),
    );
    expect(legacy?.segments).toHaveLength(1);
    expect(legacy?.embeddings).toEqual({});

    const modern = parseDiarizerStdout(
      JSON.stringify({
        segments: [
          {
            speakerId: "S1",
            startTimeSeconds: 0,
            endTimeSeconds: 4.5,
            qualityScore: 0.9,
          },
        ],
        embeddings: { S1: [0.6, 0.8] },
      }),
    );
    expect(modern?.segments).toHaveLength(1);
    expect(modern?.embeddings.S1).toEqual([0.6, 0.8]);
  });
});

describe("vector math and Hungarian assignment", () => {
  it("round-trips Float32 embeddings and computes cosine similarity", () => {
    const v = makeVec(42);
    const decoded = decodeEmbedding(encodeEmbedding(v));
    expect(decoded).not.toBeNull();
    expect(cosineSimilarity(v, decoded as Float32Array)).toBeCloseTo(1, 5);
  });

  it("solves optimal 1-to-1 rectangular assignment without greedy conflicts", () => {
    const assign = hungarianMaxAssignment([
      [0.9, 0.1],
      [0.85, 0.25],
    ]);
    // Greedy would assign both to col 0; optimal assigns row 0 -> 0, row 1 -> 1.
    expect(assign).toEqual([0, 1]);
  });

  it("merges embeddings with bounded weights and stays L2-normalized", () => {
    const a = makeVec(1);
    const b = makeVec(2);
    const merged = mergeEmbeddings(a, 10_000, b, 10_000) as Float32Array;
    expect(cosineSimilarity(merged, merged)).toBeCloseTo(1, 5);
    expect(cosineSimilarity(merged, a)).toBeGreaterThan(0.5);
    expect(cosineSimilarity(merged, b)).toBeGreaterThan(0.5);
  });
});

describe("Layer 1: voiceprint matching", () => {
  it("auto-applies high-confidence voiceprint matches and suggests moderate ones", () => {
    const jose = makeVec(101);
    const filip = makeVec(202);
    const noise = makeVec(999);

    const strongJose = perturbVec(jose, noise, 0.15); // high cosine > 0.9
    const midFilip = perturbVec(filip, noise, 0.56); // moderate cosine ~0.62

    const decisions = matchVoiceprints({
      clusters: [
        { label: "1", embedding: strongJose, speechMs: 25_000 },
        { label: "2", embedding: midFilip, speechMs: 20_000 },
      ],
      voiceprints: [
        {
          id: "vp-jose",
          displayName: "José Rodríguez",
          nameNorm: "josé rodríguez",
          embedding: jose,
          sampleCount: 3,
          totalSpeechMs: 90_000,
        },
        {
          id: "vp-filip",
          displayName: "Filip Srezoski",
          nameNorm: "filip srezoski",
          embedding: filip,
          sampleCount: 1,
          totalSpeechMs: 30_000,
        },
      ],
      attendeeNames: ["José Rodríguez"],
      folderRegularNames: [],
      ownerName: "Marcos Francisco",
    });

    const d1 = decisions.find((d) => d.label === "1");
    expect(d1?.displayName).toBe("José Rodríguez");
    expect(d1?.decision).toBe("auto");

    const d2 = decisions.find((d) => d.label === "2");
    expect(d2?.displayName).toBe("Filip Srezoski");
    expect(d2?.decision).toBe("suggest");
  });

  it("ignores clusters shorter than MIN_MATCH_SPEECH_MS", () => {
    const jose = makeVec(101);
    const decisions = matchVoiceprints({
      clusters: [{ label: "1", embedding: jose, speechMs: 1_200 }],
      voiceprints: [
        {
          id: "vp-jose",
          displayName: "José",
          nameNorm: "josé",
          embedding: jose,
          sampleCount: 1,
          totalSpeechMs: 20_000,
        },
      ],
      attendeeNames: [],
      folderRegularNames: [],
    });
    expect(decisions).toEqual([]);
  });
});

describe("Layer 2: deterministic calendar 1-on-1", () => {
  it("matches the sole Them speaker against the single non-owner attendee", () => {
    const match = matchCalendarOneOnOne({
      allThemLabels: ["1"],
      attendeeNames: ["Marcos Francisco", "Aruna Patel"],
      ownerName: "Marcos Francisco",
    });
    expect(match).toEqual({ label: "1", displayName: "Aruna Patel" });
  });

  it("returns null when there are multiple Them labels or multiple other attendees", () => {
    expect(
      matchCalendarOneOnOne({
        allThemLabels: ["1", "2"],
        attendeeNames: ["Marcos Francisco", "Aruna Patel"],
        ownerName: "Marcos Francisco",
      }),
    ).toBeNull();
    expect(
      matchCalendarOneOnOne({
        allThemLabels: ["1"],
        attendeeNames: ["Marcos Francisco", "Aruna Patel", "José Rodríguez"],
        ownerName: "Marcos Francisco",
      }),
    ).toBeNull();
  });

  it("blocks calendar 1-on-1 on interview invites when the sole attendee is a recruiter not in the title", () => {
    expect(
      matchCalendarOneOnOne({
        allThemLabels: ["1"],
        attendeeNames: ["milica.talic@symphony.is"],
        ownerName: "Marcos André Heidemann Francisco",
        meetingTitle:
          "Technical Interview Report - Borislav Bosnić - Fullstack Engineers",
      }),
    ).toBeNull();

    // Still allows an interview invite when the sole attendee is actually named in the title.
    expect(
      matchCalendarOneOnOne({
        allThemLabels: ["1"],
        attendeeNames: ["Aruna Patel"],
        ownerName: "Marcos Francisco",
        meetingTitle: "Interview with Aruna Patel",
      }),
    ).toEqual({ label: "1", displayName: "Aruna Patel" });
  });

  it("blocks calendar 1-on-1 when the sole attendee's enrolled voiceprint strongly contradicts the audio", () => {
    const milicaVec = makeVec(11);
    const otherPersonVec = makeVec(99);
    expect(
      matchCalendarOneOnOne({
        allThemLabels: ["1"],
        attendeeNames: ["milica.talic@symphony.is"],
        ownerName: "Marcos Francisco",
        meetingTitle: "Sync call",
        clusterEmbeddings: new Map([["1", otherPersonVec]]),
        voiceprints: [
          {
            id: "vp-milica",
            displayName: "milica.talic@symphony.is",
            nameNorm: "milica.talic@symphony.is",
            embedding: milicaVec,
            sampleCount: 2,
            totalSpeechMs: 120_000,
          },
        ],
      }),
    ).toBeNull();
  });

  it("matches the dominant cluster in a 1-on-1 when a secondary diarization fragment is tiny (<30s and <5%)", () => {
    expect(
      matchCalendarOneOnOne({
        allThemLabels: ["1", "2"],
        attendeeNames: ["valentina.kalaj@symphony.is"],
        ownerName: "Marcos Francisco",
        meetingTitle: "Marcos / Valentina COP sync",
        clusterSpeechMs: new Map([
          ["1", 1_153_000],
          ["2", 22_000],
        ]),
      }),
    ).toEqual({ label: "1", displayName: "valentina.kalaj@symphony.is" });

    // Refuses when the second speaker talks >= 30s.
    expect(
      matchCalendarOneOnOne({
        allThemLabels: ["1", "2"],
        attendeeNames: ["valentina.kalaj@symphony.is"],
        ownerName: "Marcos Francisco",
        clusterSpeechMs: new Map([
          ["1", 1_153_000],
          ["2", 35_000],
        ]),
      }),
    ).toBeNull();
  });
});

describe("End-to-end DB enrollment and auto-identification across meetings", () => {
  it("enrolls a voiceprint on human confirmation and auto-identifies the next meeting", () => {
    const db = makeDb();
    const now = Date.now();
    const joseVec = makeVec(77);
    const noise = makeVec(88);

    db.prepare(
      `INSERT INTO settings (key, value) VALUES (?, ?)
       ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
    ).run(SETTINGS_KEYS.ownerName, "Marcos Francisco");

    // Meeting 1: user confirms Them 1 = José Rodríguez -> enrolls voiceprint.
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, created_at)
       VALUES ('m1', 'Sync 1', ?, 'transcribed', ?)`,
    ).run(now - 3600_000, now - 3600_000);
    db.prepare(
      `INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
       VALUES ('m1-s1', 'm1', 'system', 0, 0, 15000, 'Hello everyone', 'ok', '1')`,
    ).run();
    saveMeetingSpeakerEmbeddings(db, "m1", [
      { label: "1", embedding: joseVec, speechMs: 15_000 },
    ]);
    const patchRes = patchMeetingSpeaker(db, "m1", "1", {
      displayName: "José Rodríguez",
    });
    expect(patchRes).toEqual({ ok: true });

    const vpCount = (
      db.prepare("SELECT COUNT(*) AS c FROM speaker_voiceprints").get() as {
        c: number;
      }
    ).c;
    expect(vpCount).toBe(1);

    // Meeting 2: new meeting with NO calendar attendees and NO spoken name.
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, created_at)
       VALUES ('m2', 'Sync 2', ?, 'transcribed', ?)`,
    ).run(now, now);
    db.prepare(
      `INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
       VALUES ('m2-s1', 'm2', 'system', 0, 0, 20000, 'Let us review the numbers', 'ok', '2')`,
    ).run();
    saveMeetingSpeakerEmbeddings(db, "m2", [
      {
        label: "2",
        embedding: perturbVec(joseVec, noise, 0.12),
        speechMs: 20_000,
      },
    ]);

    const summary = runAutoSpeakerId(db, "m2", now);
    expect(summary.autoApplied).toHaveLength(1);
    expect(summary.autoApplied[0]?.label).toBe("2");
    expect(summary.autoApplied[0]?.displayName).toBe("José Rodríguez");
    expect(summary.autoApplied[0]?.source).toBe("voiceprint");

    const row = db
      .prepare(
        "SELECT display_name, auto_assigned, auto_source, confirmed_at FROM meeting_speakers WHERE meeting_id = 'm2' AND speaker_label = '2'",
      )
      .get() as {
      display_name: string | null;
      auto_assigned: number;
      auto_source: string | null;
      confirmed_at: number | null;
    };
    expect(row.display_name).toBe("José Rodríguez");
    expect(row.auto_assigned).toBe(1);
    expect(row.auto_source).toBe("voiceprint");
    expect(row.confirmed_at).toBeNull();

    // User undo clears auto_assigned and sets confirmed_at.
    const undo = patchMeetingSpeaker(db, "m2", "2", { displayName: null });
    expect(undo).toEqual({ ok: true });
    const afterUndo = db
      .prepare(
        "SELECT display_name, auto_assigned, confirmed_at FROM meeting_speakers WHERE meeting_id = 'm2' AND speaker_label = '2'",
      )
      .get() as {
      display_name: string | null;
      auto_assigned: number;
      confirmed_at: number | null;
    };
    expect(afterUndo.display_name).toBeNull();
    expect(afterUndo.auto_assigned).toBe(0);
    expect(afterUndo.confirmed_at).not.toBeNull();

    // Re-running auto ID never overwrites a human-confirmed (or human-cleared) row.
    const rerun = runAutoSpeakerId(db, "m2", now + 1000);
    expect(rerun.autoApplied).toEqual([]);
  });

  it("auto-applies calendar 1-on-1 when no voiceprint exists yet", () => {
    const db = makeDb();
    const now = Date.now();
    db.prepare(
      `INSERT INTO settings (key, value) VALUES (?, ?)
       ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
    ).run(SETTINGS_KEYS.ownerName, "Marcos Francisco");
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, calendar_attendees, created_at)
       VALUES ('m3', '1:1 with Aruna', ?, 'transcribed', ?, ?)`,
    ).run(
      now,
      JSON.stringify([
        { name: "Marcos Francisco", email: "m@example.com" },
        { name: "Aruna Patel", email: "a@example.com" },
      ]),
      now,
    );
    db.prepare(
      `INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
       VALUES ('m3-s1', 'm3', 'system', 0, 0, 10000, 'Hi Marcos', 'ok', '1')`,
    ).run();

    const summary = runAutoSpeakerId(db, "m3", now);
    expect(summary.autoApplied).toEqual([
      {
        label: "1",
        displayName: "Aruna Patel",
        source: "calendar_1on1",
        confidence: 1,
      },
    ]);
    // Also verify direct enrollSpeakerVoiceprint is a clean no-op when no embeddings exist.
    expect(enrollSpeakerVoiceprint(db, "m3", "1", "Aruna Patel")).toBe(false);
  });
});

describe("Layer 3: upgraded LLM identifySpeakers & verifyEvidence", () => {
  it("includes Me lines and neighbor turns in selectCandidates", () => {
    const prepared: PreparedMeeting = {
      meetingId: "m-llm",
      language: "pt",
      title: "Sync",
      context: null,
      vocabTerms: [],
      attendeeNames: ["José Rodríguez", "Filip Srezoski"],
      ownerName: "Marcos Francisco",
      folderRegularNames: ["Vukasin Savkovic"],
      segments: [
        {
          id: "s1",
          speaker: "Me",
          startMs: 0,
          speakerLabel: null,
          displayLabel: "Me",
          text: "Oi José, tudo bem?",
          enhancedText: null,
          speakerName: null,
        },
        {
          id: "s2",
          speaker: "Them",
          startMs: 3000,
          speakerLabel: "1",
          displayLabel: "Them 1",
          text: "Tudo ótimo!",
          enhancedText: null,
          speakerName: null,
        },
      ],
      chunks: [["s1", "s2"]],
      labels: { all: ["1"], confirmed: [], toIdentify: ["1"] },
      chunkTokens: 2000,
      summary: { instructions: "", contextBudget: 4000 },
      inputHash: "h",
    };

    const { lines } = selectCandidates(prepared, 2000);
    expect(lines.map((l) => l.id)).toEqual(["s1", "s2"]);

    const prompt = buildIdentifySystemPrompt({
      labels: ["1"],
      title: prepared.title,
      context: null,
      attendeeNames: prepared.attendeeNames,
      ownerName: prepared.ownerName,
      folderRegularNames: prepared.folderRegularNames,
    });
    expect(prompt).toContain("Marcos Francisco");
    expect(prompt).toContain("José Rodríguez");
    expect(prompt).toContain("Vukasin Savkovic");
  });

  it("accepts multilingual self-intros (PT/ES/FR/DE), rejects owner name, and allows calendar-grounded deduction", () => {
    expect(looksSelfIdentifying("oi, aqui é o joão da infra", "joão")).toBe(
      true,
    );
    expect(looksSelfIdentifying("olá, sou a maria", "maria")).toBe(true);
    expect(looksSelfIdentifying("hola, me llamo carlos", "carlos")).toBe(true);
    expect(looksSelfIdentifying("bonjour, je suis luc", "luc")).toBe(true);
    expect(looksSelfIdentifying("hallo, ich bin hans", "hans")).toBe(true);

    const prepared: PreparedMeeting = {
      meetingId: "m-verify",
      language: "en",
      title: "Atlas sync",
      context: null,
      vocabTerms: [],
      attendeeNames: ["Marcos Francisco", "Filip Srezoski"],
      ownerName: "Marcos Francisco",
      segments: [
        {
          id: "s1",
          speaker: "Them",
          startMs: 1000,
          speakerLabel: "1",
          displayLabel: "Them 1",
          text: "Philip and Luca are mostly done, I was just checking in.",
          enhancedText: null,
          speakerName: null,
        },
      ],
      chunks: [["s1"]],
      labels: { all: ["1"], confirmed: [], toIdentify: ["1"] },
      chunkTokens: 2000,
      summary: { instructions: "", contextBudget: 4000 },
      inputHash: "h",
    };

    // Owner name on Them label is rejected.
    const ownerProposal = verifyEvidence(
      prepared,
      [
        {
          unitKey: "candidates",
          llmCallId: 1,
          seq: 0,
          segmentId: "s1",
          quote: "Philip and Luca are mostly done",
          label: "1",
          kind: "name",
          name: "Marcos Francisco",
        },
      ],
      [{ unitKey: "candidates", segmentIds: ["s1"] }],
    );
    expect(ownerProposal.suggestions).toEqual([]);
    expect(ownerProposal.verdicts[0]?.reason).toBe("label_echo");

    // Exact calendar attendee passes via calendar-grounded deduction even when
    // the quote uses elimination rather than repeating the attendee's own name.
    const calProposal = verifyEvidence(
      prepared,
      [
        {
          unitKey: "candidates",
          llmCallId: 1,
          seq: 0,
          segmentId: "s1",
          quote: "Philip and Luca are mostly done, I was just checking in.",
          label: "1",
          kind: "name",
          name: "Filip Srezoski",
        },
      ],
      [{ unitKey: "candidates", segmentIds: ["s1"] }],
    );
    expect(calProposal.suggestions).toHaveLength(1);
    expect(calProposal.suggestions[0]?.name).toBe("Filip Srezoski");
  });
});

describe("Voiceprint hygiene, outlier guard, negative feedback & rebuild", () => {
  it("blocks generic role labels from creating voiceprints while allowing real names", () => {
    expect(isGenericRoleLabel("Candidate")).toBe(true);
    expect(isGenericRoleLabel("candidato")).toBe(true);
    expect(isGenericRoleLabel("Interviewer")).toBe(true);
    expect(isGenericRoleLabel("Speaker 1")).toBe(true);
    expect(isGenericRoleLabel("Them 2")).toBe(true);
    expect(isGenericRoleLabel("Alexander")).toBe(false);
    expect(isGenericRoleLabel("Milana")).toBe(false);

    const db = makeDb();
    const now = Date.now();
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, created_at)
       VALUES ('m-cand', 'Interview', ?, 'transcribed', ?)`,
    ).run(now, now);
    saveMeetingSpeakerEmbeddings(db, "m-cand", [
      { label: "1", embedding: makeVec(101), speechMs: 60_000 },
    ]);
    const res = enrollSpeakerVoiceprintDetailed(db, "m-cand", "1", "Candidate");
    expect(res).toEqual({ enrolled: false, reason: "generic_role" });
    const count = (
      db.prepare("SELECT COUNT(*) AS c FROM speaker_voiceprints").get() as {
        c: number;
      }
    ).c;
    expect(count).toBe(0);
  });

  it("rejects acoustically incompatible outlier samples on established voiceprints", () => {
    const db = makeDb();
    const now = Date.now();
    const realVec = makeVec(201);
    const otherPersonVec = makeVec(999);
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, created_at)
       VALUES ('m-a', 'Call A', ?, 'transcribed', ?),
              ('m-b', 'Call B', ?, 'transcribed', ?)`,
    ).run(now, now, now, now);
    saveMeetingSpeakerEmbeddings(db, "m-a", [
      { label: "1", embedding: realVec, speechMs: 45_000 },
    ]);
    saveMeetingSpeakerEmbeddings(db, "m-b", [
      { label: "1", embedding: otherPersonVec, speechMs: 25_000 },
    ]);

    const first = enrollSpeakerVoiceprintDetailed(db, "m-a", "1", "Sovrin");
    expect(first.enrolled).toBe(true);

    // Enrolling an orthogonal voice under the same name must be skipped!
    const second = enrollSpeakerVoiceprintDetailed(db, "m-b", "1", "Sovrin");
    expect(second.enrolled).toBe(false);
    expect(second.reason).toBe("outlier");

    // Stored embedding stays untouched (cosine ~1.0 with realVec).
    const row = db
      .prepare("SELECT embedding, sample_count FROM speaker_voiceprints")
      .get() as { embedding: Uint8Array; sample_count: number };
    expect(row.sample_count).toBe(1);
    expect(
      cosineSimilarity(decodeEmbedding(row.embedding)!, realVec),
    ).toBeGreaterThan(0.999);
  });

  it("requires >= 15s speech for auto-apply while allowing 8-15s to suggest", () => {
    const v = makeVec(301);
    const vp = {
      id: "vp-1",
      displayName: "Milana",
      nameNorm: "milana",
      embedding: v,
      sampleCount: 2,
      totalSpeechMs: 120_000,
    };
    const shortAuto = matchVoiceprints({
      clusters: [{ label: "1", embedding: v, speechMs: 10_000 }],
      voiceprints: [vp],
      attendeeNames: [],
      folderRegularNames: [],
    });
    expect(shortAuto).toHaveLength(1);
    expect(shortAuto[0]?.decision).toBe("suggest");

    const longAuto = matchVoiceprints({
      clusters: [{ label: "1", embedding: v, speechMs: 20_000 }],
      voiceprints: [vp],
      attendeeNames: [],
      folderRegularNames: [],
    });
    expect(longAuto).toHaveLength(1);
    expect(longAuto[0]?.decision).toBe("auto");

    const tinyNoise = matchVoiceprints({
      clusters: [{ label: "1", embedding: v, speechMs: 5_000 }],
      voiceprints: [vp],
      attendeeNames: [],
      folderRegularNames: [],
    });
    expect(tinyNoise).toEqual([]);
  });

  it("unassigns a speaker, records negative feedback, and rebuilds the voiceprint cleanly", () => {
    const db = makeDb();
    const now = Date.now();
    const v1 = makeVec(401);
    const v2 = perturbVec(v1, makeVec(402), 0.15);
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, created_at)
       VALUES ('m1', 'Good Call', ?, 'transcribed', ?),
              ('m2', 'Wrong Call', ?, 'transcribed', ?)`,
    ).run(now, now, now, now);
    db.prepare(
      `INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
       VALUES ('s1', 'm1', 'system', 0, 0, 30000, 'Hi', 'ok', '1'),
              ('s2', 'm2', 'system', 0, 0, 30000, 'Hey', 'ok', '1')`,
    ).run();
    saveMeetingSpeakerEmbeddings(db, "m1", [
      { label: "1", embedding: v1, speechMs: 30_000 },
    ]);
    saveMeetingSpeakerEmbeddings(db, "m2", [
      { label: "1", embedding: v2, speechMs: 30_000 },
    ]);

    patchMeetingSpeaker(db, "m1", "1", { displayName: "Alexander" });
    patchMeetingSpeaker(db, "m2", "1", { displayName: "Alexander" });

    const vp = db
      .prepare(
        "SELECT id, sample_count FROM speaker_voiceprints WHERE name_norm = 'alexander'",
      )
      .get() as { id: string; sample_count: number };
    expect(vp.sample_count).toBe(2);

    // Unassign m2 ("Not this person") -> rebuilds voiceprint from m1 only & records rejection!
    const un = unassignSpeakerMatch(db, {
      meetingId: "m2",
      speakerLabel: "1",
      voiceprintId: vp.id,
    });
    expect(un).toEqual({ ok: true, rebuilt: true });

    const after = db
      .prepare(
        "SELECT embedding, sample_count FROM speaker_voiceprints WHERE id = ?",
      )
      .get(vp.id) as { embedding: Uint8Array; sample_count: number };
    expect(after.sample_count).toBe(1);
    expect(
      cosineSimilarity(decodeEmbedding(after.embedding)!, v1),
    ).toBeGreaterThan(0.999);

    // Re-running auto-ID on m2 MUST NOT re-suggest or auto-assign Alexander!
    const rerun = runAutoSpeakerId(db, "m2", now + 1000);
    expect(rerun.autoApplied).toEqual([]);
    expect(rerun.suggested).toEqual([]);
  });

  it("merges voiceprints by unifying meeting_speakers, migrating rejections, and rebuilding centroid", () => {
    const db = makeDb();
    const now = Date.now();
    const v1 = makeVec(501);
    const v2 = perturbVec(v1, makeVec(502), 0.1);
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, created_at)
       VALUES ('m1', 'Call 1', ?, 'transcribed', ?),
              ('m2', 'Call 2', ?, 'transcribed', ?)`,
    ).run(now, now, now, now);
    db.prepare(
      `INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
       VALUES ('ms1', 'm1', 'system', 0, 0, 40000, 'Hi', 'ok', '1'),
              ('ms2', 'm2', 'system', 0, 0, 40000, 'Hey', 'ok', '1')`,
    ).run();
    saveMeetingSpeakerEmbeddings(db, "m1", [
      { label: "1", embedding: v1, speechMs: 40_000 },
    ]);
    saveMeetingSpeakerEmbeddings(db, "m2", [
      { label: "1", embedding: v2, speechMs: 40_000 },
    ]);

    patchMeetingSpeaker(db, "m1", "1", { displayName: "Ivan" });
    patchMeetingSpeaker(db, "m2", "1", { displayName: "ivan@symphony.is" });

    const src = db
      .prepare(
        "SELECT id FROM speaker_voiceprints WHERE name_norm = 'ivan@symphony.is'",
      )
      .get() as { id: string };
    const tgt = db
      .prepare("SELECT id FROM speaker_voiceprints WHERE name_norm = 'ivan'")
      .get() as { id: string };

    const merged = mergeVoiceprints(db, src.id, tgt.id);
    expect(merged.ok).toBe(true);
    if (merged.ok) {
      expect(merged.voiceprint.sampleCount).toBe(2);
      expect(merged.voiceprint.aliases).toContain("ivan@symphony.is");
    }

    // m2's meeting_speakers row is now unified to "Ivan"
    const m2Spk = db
      .prepare(
        "SELECT display_name FROM meeting_speakers WHERE meeting_id = 'm2' AND speaker_label = '1'",
      )
      .get() as { display_name: string };
    expect(m2Spk.display_name).toBe("Ivan");

    // Manual rebuild returns the exact same clean count
    const reb = rebuildVoiceprintFromConfirmedMeetings(db, tgt.id);
    expect(reb.rebuilt).toBe(true);
    expect(reb.sampleCount).toBe(2);
  });

  it("marks noise clusters permanently, deletes embeddings, rebuilds voiceprints, and blocks re-indexing", () => {
    const db = makeDb();
    const now = Date.now();
    const realVec = makeVec(601);
    const noiseVec = perturbVec(realVec, makeVec(602), 0.1);
    db.prepare(
      `INSERT INTO meetings (id, title, started_at, status, created_at)
       VALUES ('m1', 'Real Call', ?, 'transcribed', ?),
              ('m2', 'Noisy Call', ?, 'transcribed', ?)`,
    ).run(now, now, now, now);
    db.prepare(
      `INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
       VALUES ('ns1', 'm1', 'system', 0, 0, 40000, 'Real speech', 'ok', '1'),
              ('ns2', 'm2', 'system', 0, 0, 40000, 'Oh oh', 'ok', '1')`,
    ).run();
    saveMeetingSpeakerEmbeddings(db, "m1", [
      { label: "1", embedding: realVec, speechMs: 40_000 },
    ]);
    saveMeetingSpeakerEmbeddings(db, "m2", [
      { label: "1", embedding: noiseVec, speechMs: 40_000 },
    ]);

    patchMeetingSpeaker(db, "m1", "1", { displayName: "Milana" });
    patchMeetingSpeaker(db, "m2", "1", { displayName: "Milana" });

    // Mark m2/1 as noise -> deletes embedding, clears speaker, rebuilds Milana to 1 sample!
    const res = markSpeakersAsNoise(
      db,
      [{ meetingId: "m2", speakerLabel: "1" }],
      now + 500,
    );
    expect(res).toEqual({ ok: true, markedCount: 1, rebuiltVoiceprints: 1 });

    const remainingEmb = db
      .prepare(
        "SELECT COUNT(*) AS c FROM meeting_speaker_embeddings WHERE meeting_id = 'm2' AND speaker_label = '1'",
      )
      .get() as { c: number };
    expect(remainingEmb.c).toBe(0);

    const vp = db
      .prepare(
        "SELECT embedding, sample_count FROM speaker_voiceprints WHERE name_norm = 'milana'",
      )
      .get() as { embedding: Uint8Array; sample_count: number };
    expect(vp.sample_count).toBe(1);
    expect(
      cosineSimilarity(decodeEmbedding(vp.embedding)!, realVec),
    ).toBeGreaterThan(0.999);

    // Future re-index (saveMeetingSpeakerEmbeddings) MUST skip noise-marked label!
    saveMeetingSpeakerEmbeddings(db, "m2", [
      { label: "1", embedding: noiseVec, speechMs: 40_000 },
    ]);
    const afterReindex = db
      .prepare(
        "SELECT COUNT(*) AS c FROM meeting_speaker_embeddings WHERE meeting_id = 'm2' AND speaker_label = '1'",
      )
      .get() as { c: number };
    expect(afterReindex.c).toBe(0);

    // And runAutoSpeakerId must never match it.
    const rerun = runAutoSpeakerId(db, "m2", now + 1000);
    expect(rerun.autoApplied).toEqual([]);
    expect(rerun.suggested).toEqual([]);
  });

  it("computes PCM16 RMS accurately to distinguish silence from speech", () => {
    const silent = new Uint8Array(44 + 3200);
    expect(wavPcm16Rms(silent)).toBe(0);

    const loud = new Uint8Array(44 + 3200);
    const dv = new DataView(loud.buffer);
    for (let off = 44; off + 1 < loud.byteLength; off += 2) {
      dv.setInt16(off, 2000, true);
    }
    expect(wavPcm16Rms(loud)).toBeCloseTo(2000, 0);
  });

  it("ignores legacy generic-role and isOwner voiceprints during matching", () => {
    const candVec = makeVec(31);
    const ownerVec = makeVec(32);
    const decisions = matchVoiceprints({
      clusters: [
        { label: "1", embedding: candVec, speechMs: 60_000 },
        { label: "2", embedding: ownerVec, speechMs: 60_000 },
      ],
      voiceprints: [
        {
          id: "vp-cand",
          displayName: "Candidate",
          nameNorm: "candidate",
          embedding: candVec,
          sampleCount: 2,
          totalSpeechMs: 120_000,
        },
        {
          id: "vp-owner",
          displayName: "Renamed Owner",
          nameNorm: "renamed owner",
          isOwner: true,
          embedding: ownerVec,
          sampleCount: 2,
          totalSpeechMs: 120_000,
        },
      ],
      attendeeNames: [],
      folderRegularNames: [],
      includeOwner: false,
    });
    expect(decisions).toEqual([]);
  });

  it("marks newly enrolled owner voiceprint is_owner=1 when owner_name matches and cleans legacy v67 data on v68 migration", () => {
    const db = makeDb();
    const now = Date.now();
    const ownerVec = makeVec(41);
    const candVec = makeVec(42);

    db.prepare(
      `INSERT INTO settings (key, value) VALUES (?, ?)
       ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
    ).run(SETTINGS_KEYS.ownerName, "Marcos André Heidemann Francisco");

    // Simulate a pre-v68 database with a legacy "Candidate" voiceprint, an
    // unconfirmed auto-assigned "Candidate" speaker row, and an owner row with is_owner=0.
    db.prepare(
      `INSERT INTO meetings (id, title, status, started_at, duration_ms, created_at)
       VALUES ('m-legacy', 'Interview', 'summarized', ?, 60000, ?)`,
    ).run(now, now);
    db.prepare(
      `INSERT INTO speaker_voiceprints
         (id, display_name, name_norm, embedding, sample_count, total_speech_ms, is_owner, updated_at, created_at)
       VALUES ('vp-cand', 'Candidate', 'candidate', ?, 2, 120000, 0, ?, ?),
              ('vp-owner', 'Marcos André Heidemann Francisco', 'marcos andré heidemann francisco', ?, 2, 120000, 0, ?, ?)`,
    ).run(
      encodeEmbedding(candVec),
      now,
      now,
      encodeEmbedding(ownerVec),
      now,
      now,
    );
    db.prepare(
      `INSERT INTO meeting_speakers
         (meeting_id, speaker_label, display_name, auto_assigned, auto_source, auto_confidence, updated_at)
       VALUES ('m-legacy', '1', 'Candidate', 1, 'voiceprint', 0.76, ?)`,
    ).run(now);

    // Rewind schema_version to 67 and re-run migrations.
    db.prepare("UPDATE schema_version SET version = 67 WHERE id = 1").run();
    initSchema(db);

    const remainingVps = db
      .prepare("SELECT id, display_name, is_owner FROM speaker_voiceprints")
      .all() as unknown as {
      id: string;
      display_name: string;
      is_owner: number;
    }[];
    expect(remainingVps).toEqual([
      {
        id: "vp-owner",
        display_name: "Marcos André Heidemann Francisco",
        is_owner: 1,
      },
    ]);

    const spkRow = db
      .prepare(
        "SELECT display_name, auto_assigned, auto_source FROM meeting_speakers WHERE meeting_id = 'm-legacy' AND speaker_label = '1'",
      )
      .get() as {
      display_name: string | null;
      auto_assigned: number;
      auto_source: string | null;
    };
    expect(spkRow).toEqual({
      display_name: null,
      auto_assigned: 0,
      auto_source: null,
    });
  });
});
