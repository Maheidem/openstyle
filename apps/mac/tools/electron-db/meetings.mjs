// Runs the meeting rules of the Electron app. One JSON line `[rule, ...values]` gives one answer. It
// starts with U+001E, because the server also writes its log to the output.
import { createInterface } from "node:readline";
import { main, repo, server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
const merge = await server("meetings/merge.ts");
const { removeRepeatedWords } = await server("meetings/repeat-words.ts");
const labels = await server("meetings/speaker-labels.ts");
const segmenter = await server("meetings/segmenter.ts");
const vad = await server("meetings/vad.ts");
const context = await server("meetings/context-terms.ts");
const bias = await server("meetings/bias-terms.ts");
const vocabulary = await server("vocabulary-bias.ts");
const speakers = await server("meetings/speaker-names.ts");
const language = await server("meetings/language.ts");
globalThis.__dirname = repo; // the build of the app gives it
const devices = await main("meeting-devices.ts");
const frames = await main("meeting-capture-protocol.ts");
const audio = await server("audio/wav.ts");
const { createResampler } = await server("audio/resample.ts");
const calendar = await main("calendar.ts");
const diarize = await server("meetings/diarize.ts");
const carry = await server("meetings/speaker-carry.ts");
const { createRequire } = await import("node:module");
const tinyld = createRequire(`${repo}/apps/server/package.json`)("tinyld");
const repair = await server("meetings/track-repair.ts");

const correct = await server("meetings/workflow/nodes/correct-chunk.ts");
const chunking = await server("meetings/workflow/chunking.ts");
const spelling = await server("meetings/vocab-spelling.ts");
const people = await server("meetings/speaker-spelling.ts");
const identify = await server("meetings/workflow/nodes/identify-speakers.ts");
const evidence = await server("meetings/workflow/nodes/verify-evidence.ts");
const prompts = await server("meetings/workflow/prompts.ts");
const summary = await server("meetings/workflow/summary-pure.ts");
const schemas = await server("meetings/workflow/schemas.ts");
const tagging = await server("meetings/workflow/nodes/suggest-tags.ts");
const titles = await server("meetings/meeting-title.ts");
const { planPoolStart } = await server("mlx-llm/pool.ts");
const { memoryBudgetBytes } = await server("mlx-llm/fit.ts");
const unit = await server("meetings/workflow/unit.ts");
const faults = await server("llm/gateway-errors.ts");
const types = await server("meetings/workflow/types.ts");
const { inputHash } = await server("meetings/input-hash.ts");
const chunker = await server("search/chunker.ts");
const fts = await server("search/fts.ts");
const overview = await server("meetings/folder-overview-pure.ts");
const notes = await server("meetings/folder-description.ts");
const standing = await server("meetings/folder-standing.ts");
const memory = await server("meetings/workflow/folder-memory.ts");
const voices = await server("meetings/speaker-auto-id.ts");
const person = (p) => ({ ...p, embedding: new Float32Array(p.embedding) });
const retrieve = await server("search/retrieve.ts");
const embedder = await server("search/embedder.ts");

/** One question with answers from a list, through the route of the app. */
async function route(c) {
  const calls = [];
  const state = { stopped: null, cancelled: false, lost: 0, splits: 0 };
  const signal = { aborted: false };
  const ctx = {
    signal,
    isCancelled: () => state.cancelled,
    isStopped: () => state.stopped !== null,
    stopRun: (kind) => {
      state.stopped = kind;
    },
    recordLost: () => state.lost++,
  };
  const tokensOf = (members) => members.reduce((n, m) => n + c.tokens[m], 0);
  const leaves = [];
  const faultOf = (f, id) => {
    const facts = {
      callId: id,
      attempt: id === null ? null : calls.length,
      finishReason: f.finish ?? null,
      rawFinishReason: f.finish ?? null,
    };
    const init = {
      message: f.message ?? "a  fault",
      facts,
      runWide: f.for_all,
    };
    switch (f.kind) {
      case "length":
        return f.input
          ? new faults.ContextExceededError({
              ...init,
              source: f.sent ? "provider" : "estimate",
            })
          : new faults.LengthError({
              ...init,
              where: "output",
              cutText: "cut",
            });
      case "reasoning_leak":
        return new faults.ReasoningLeakError(init);
      case "cancelled":
        return new faults.CancelledError({
          ...init,
          phase: f.sent ? "in_flight" : "queued",
        });
      case "schema":
        return new faults.SchemaError(init);
      case "provider_auth":
        return new faults.ProviderError({ ...init, reason: "auth" });
      default:
        return new faults.ModelUnavailableError(init);
    }
  };
  await unit.runUnitRoute(
    {
      node: "correctChunk",
      ctx,
      profile: {
        maxOutputTokens: c.cap,
        reasoning: { mode: c.thinks ? "bounded" : "off" },
      },
      minSplitTokens: c.least,
      minSplitTokensInput: c.least_input ?? undefined,
      tokensOf,
      maxOutput: (m, p) =>
        tokensOf(m) + (p.reasoning.mode === "bounded" ? 1000 : 0),
      fits: (m, out) => tokensOf(m) + out <= c.window,
      call: async ({ key, members, profile, maxOutputTokens }) => {
        const f = c.script[calls.length % c.script.length];
        calls.push([key, members, profile.reasoning.mode, maxOutputTokens]);
        if (f.cancels) state.cancelled = signal.aborted = true;
        if (f.stops) state.stopped = "other";
        const id = f.row ? calls.length : null;
        if (!f.kind) return { callId: id };
        throw faultOf(f, id);
      },
      onSplit: () => state.splits++,
      onLeafEnd: (l) =>
        leaves.push([
          l.key,
          l.members,
          l.status,
          l.result?.callId ?? null,
          l.failure,
        ]),
    },
    "chunk:1",
    c.tokens.map((_, i) => i),
  );
  return {
    calls,
    leaves,
    stopped: state.stopped,
    lost: state.lost,
    splits: state.splits,
  };
}

/** How many units run until the run stops. */
function breaker(units) {
  const count = unit.createBreaker();
  let stopped = null;
  const ctx = { stopRun: (kind) => (stopped ??= kind) };
  return units.map((leaves) => {
    unit.recordUnitEnd(
      count,
      ctx,
      leaves.map((kind) =>
        kind === "ok" || kind === "skipped"
          ? { status: kind, failure: null }
          : { status: "failed", failure: { kind } },
      ),
    );
    return stopped;
  });
}

/** The parse of one answer, as the gateway does it. Null: it does not have the form. */
function readStage(stage, text) {
  let value;
  try {
    value = JSON.parse(text);
  } catch {
    return null;
  }
  const parsed = schemas.summaryStageStepSchema(stage).zod.safeParse(value);
  return parsed.success ? parsed.data : null;
}

const rules = {
  loops: merge.collapseInSegmentLoops,
  hallucination: merge.isHallucination,
  filter_repeats: merge.filterConsecutiveRepeats,
  merge: (mic, system, sync, terms) =>
    merge.mergeTranscript(mic, system, sync ?? undefined, terms),
  markdown: merge.formatTranscriptMarkdown,
  repeated: removeRepeatedWords,
  name: labels.normalizeName,
  role: labels.isGenericRoleLabel,
  rates: repair.matchRateMismatch,
  repair: repair.planTrackRepair,
  diarizer: (output) => diarize.parseDiarizerStdout(output)?.segments,
  long: diarize.longTurns,
  winners: (spans, turns) => {
    const winners = spans.map((s) => diarize.speakerWinnerFor(s, turns));
    const rows = spans.map((s, id) => ({ ...s, id: String(id) }));
    const labels = diarize.assignSpeakerLabels(rows, turns);
    return [winners, labels.map((l) => l.speakerLabel)];
  },
  carry: (oldSpans, newSpans, rows) => {
    const map = carry.matchSpeakerLabels(oldSpans, newSpans);
    const kept = carry.carrySpeakerRows(rows, map);
    return [Object.fromEntries(map), kept.rows, kept.lost];
  },
  tinyld: (text, declared) =>
    language.pickDeclaredLanguage(text, declared, tinyld.detectAll),
  calendar: async (output, now) => {
    const run = async () => output;
    const events = await calendar.listEvents(0, 1, run);
    const picked = events && calendar.pickCurrentEvent(events, now);
    return [
      await calendar.calendarAuthStatus(run),
      events,
      picked && calendar.clampEvent(picked),
    ];
  },
  iso: (ms) => new Date(ms).toISOString(),
  // What one start does with the setting, the list of the helper and the choice of the person.
  devices: (setting, line, chosenMicName, confirmed) => {
    const snapshot = devices.parseDeviceSnapshot(line);
    const memory = devices.parseDeviceMemory(setting);
    if (!snapshot) return [memory];
    const seen = devices.rememberDefaultInput(memory, snapshot);
    const plan = devices.planMeetingDevices({
      snapshot,
      chosenMicName,
      memory: seen,
    });
    const asks = devices.needsConfirmation(plan, confirmed);
    return [memory, seen, plan, asks, devices.rememberMeeting(seen, plan)];
  },
  frames: (chunks) => {
    const all = [];
    const parser = frames.createFrameParser((channel, pcm) => {
      all.push([channel === "M" ? "mic" : "system", [...pcm]]);
    });
    try {
      for (const chunk of chunks) parser.push(Buffer.from(chunk));
    } catch {
      all.push("broken");
    }
    return all;
  },
  resample: (pcm, up, down) => {
    const resampler = createResampler(Int16Array.from(pcm), up, down);
    const out = new Int16Array(resampler.total);
    resampler.read(out);
    return [...out];
  },
  wav: (file) => {
    const sound = audio.readWavPcm16(file);
    return [sound.sampleRate, [...sound.pcm]];
  },
  repair_file: (folder) => {
    const done = repair.repairSystemTrack(folder);
    return done && { fromRate: done.fromRate, toRate: done.toRate };
  },
  context: context.extractContextTerms,
  hints: (owner, calendar_attendees, context) =>
    bias.buildMeetingBiasTerms({ calendar_attendees, context }, owner),
  vocabulary: vocabulary.mergeContextVocabTerms,
  names: (segments, rows) => {
    speakers.resolveSpeakerNames(segments, rows);
    return segments;
  },
  probe: (mic, system) => {
    const found = language.pickProbeSegment(mic, system);
    return (
      found && [found.source, { startMs: found.startMs, endMs: found.endMs }]
    );
  },
  segment: (file, turns) => segmenter.segmentWavFile(file, turns),
  speech: vad.attachSpeechSpans,
  vad: (stdout) =>
    vad.detectSpeechSpans(import.meta.filename, 0, {
      resolveBinaryPath: () => "helper",
      resolveModelsDirPath: () => "models",
      execFile: async () => ({ stdout, stderr: "" }),
    }),
  mixed: segmenter.isMixedChunk,
  corrections: (raw, segments, callId) => {
    const all = correct.checkCorrections(raw, segments, callId);
    return [all.corrections, all.dropped];
  },
  last_texts: (segmentIds, corrections, raw, seen) =>
    correct.mergeStages(
      [{ status: "ok", segmentIds, corrections }],
      new Map(Object.entries(raw)),
      new Map(Object.entries(seen)),
    )[0].corrections,
  label: correct.stripSpeakerLabel,
  pool_plan: (loaded, modelId, peakBytes, limit) => {
    const plan = planPoolStart(loaded, { modelId, peakBytes }, limit);
    return plan.ok ? plan.evict : [plan.blockers, plan.neededBytes];
  },
  pool_budget: (ram, speech) => Math.round(memoryBudgetBytes(ram, speech)),
  fits: (contextWindow, input, most) =>
    unit.fitsContext({ contextWindow }, input, most),
  route,
  breaker,
  input_hash: inputHash,
  run_end: types.deriveRunStatus,
  fold: types.foldStatus,
  sample: tagging.sampleLines,
  tags: tagging.suggestedTagNames,
  title: titles.cleanTitle,
  overview: (overview) => titles.overviewOf(JSON.stringify({ overview }), null),
  overview_of: titles.overviewOf,
  may_title: titles.aiMayWriteTitle,
  prompt: (name, ...args) => prompts[name](...args),
  read_stage: readStage,
  read_cut: (stage, text) =>
    summary.repairCutAnswer(
      text,
      schemas.summaryStageStepSchema(stage).zod,
      schemas.SUMMARY_STAGE_LISTS[stage],
    ),
  cut_overview: summary.repairCutOverview,
  for_later: (items, timings) =>
    summary.withoutDuringCall(items, timings).items,
  join: (answers, lines) => {
    const all = summary.mergeSummaryAnswers(answers, lines);
    return [all.items, all.droppedDecisions, all.droppedQuestions];
  },
  owners: (actionItems, labels, transcript) => {
    const all = summary.withSupportedOwners(
      { actionItems },
      labels,
      transcript,
    );
    return [all.items.actionItems, all.dropped];
  },
  same: schemas.sameItem,
  repeats_task: schemas.repeatsActionItem,
  summary_page: summary.renderSummaryMarkdown,
  summary_calls: (tokens, budget) => [
    summary.plannedSummaryParts(tokens, budget),
    summary.plannedSummaryCalls(tokens, budget).calls,
  ],
  candidates: (segments, toIdentify, budget) => {
    const found = identify.selectCandidates(
      { segments, labels: { toIdentify } },
      budget,
    );
    return [found.lines.map((l) => l.id), found.stats];
  },
  verify: ({ open, context, ...known }, proposals, shown) => {
    const prepared = {
      ...known,
      contextWithFolder: context,
      labels: { toIdentify: open },
    };
    const found = evidence.verifyEvidence(prepared, proposals, shown);
    return [found.verdicts, found.suggestions];
  },
  spelling: spelling.fixVocabSpelling,
  person: people.fixNameSpelling,
  distance: people.distanceAtMostOne,
  pieces: (lines, budget) =>
    chunking
      .chunkForEnhance(
        lines.map((l) => ({ ...l, speaker: l.displayLabel })),
        budget,
      )
      .map((piece) => piece.map((l) => l.id)),
  overlap: (texts, budget) =>
    chunking.chunkTranscript(
      texts.map((text) => ({ speaker: "Me", startMs: 0, endMs: 0, text })),
      budget,
    ),
  round: Math.round,
  align: (start, words, turns, source) =>
    segmenter.splitAlignedChunk(
      { startMs: start, endMs: 0 },
      words,
      turns,
      source ?? undefined,
    ),
  chunks: (segments, language) => chunker.buildChunks(segments, language),
  chunk_hash: chunker.chunkTextHash,
  fts_query: fts.ftsQuery,
  overview_keys: (meeting, text) => [
    overview.actionItemKey(meeting, text),
    overview.curatedItemKey("decision", text),
    overview.curatedItemKey("question", text),
  ],
  overview_cut: notes.cutText,
  folder_prompts: (folderName, description, language, lines) => [
    notes.buildFolderDescriptionSystemPrompt({ folderName, language }),
    notes.buildFolderDescriptionUserPrompt(lines),
    standing.buildStandingSystemPrompt({ folderName, description, language }),
    standing.buildStandingUserPrompt(lines),
  ],
  folder_formats: () =>
    [
      notes.FOLDER_DESCRIPTION_STEP_SCHEMA,
      standing.FOLDER_STANDING_STEP_SCHEMA,
    ].map((s) => [s.name, s.version]),
  folder_groups: (lines, contextWindow, system) =>
    [300, 900].map((most) => {
      const room = notes.noteBudget({ contextWindow }, system, most);
      const input = most === 900 ? standing.STANDING_MAX_INPUT_TOKENS : room;
      return notes.groupLines(lines, Math.min(input, room));
    }),
  folder_description: notes.cleanDescription,
  folder_points: standing.cleanBullets,
  voice_blend: (a, x, b, y) => {
    const [one, two] = [a, b].map(voices.normalizeEmbedding);
    if (!one || !two) return [one && [...one], two && [...two]];
    const both = voices.mergeEmbeddings(one, x, two, y);
    return [voices.cosineSimilarity(one, two), both && [...both]];
  },
  voice_assign: voices.hungarianMaxAssignment,
  voice_aliases: (json, name) => [
    voices.parseAliases(json),
    voices.cleanAliases(voices.parseAliases(json), name),
  ],
  voice_find: (input) =>
    voices.matchVoiceprints({
      ...input,
      clusters: input.clusters.map(person),
      voiceprints: input.voiceprints.map(person),
      rejectedPairs: new Set(input.rejected.map((r) => r.join("\0"))),
    }),
  voice_only_guest: (input) => {
    const map = (pairs) => (pairs.length ? new Map(pairs) : undefined);
    return voices.matchCalendarOneOnOne({
      ...input,
      voiceprints: input.voiceprints.map(person),
      clusterSpeechMs: map(input.speech),
      clusterEmbeddings: map(
        input.vectors.map(([l, v]) => [l, new Float32Array(v)]),
      ),
    });
  },
  memory_terms: (texts, own) => {
    const terms = memory.extractFolderTerms(texts);
    return [terms, memory.mergeTerms(own, terms)];
  },
  memory_text: (places) => {
    const built = memory.buildFolderMemoryBlock(places);
    return built && [built.block, built.used.map((u) => u.chunkId)];
  },
  folder_items: (raw, names, most) =>
    standing
      .cleanCuratedItems(raw, new Map(names), most)
      .map((i) => [i.text, i.aliases]),
  overview_gist: (json, markdown) =>
    overview.gistOf(overview.parseSummary(json), markdown),
  overview_note: (row) => notes.noteOfSummary(row)?.line,
  overview_language: (rows) =>
    notes.dominantLanguage(rows.flatMap((r) => notes.noteOfSummary(r) ?? [])),
  overview_groups: (meetings) => {
    const all = overview.collectSummaryItems(meetings);
    const place = new Map(meetings.map((m, i) => [m.id, i]));
    return [all.decisions, all.actions, all.questions].map((list, i) =>
      overview.groupItems(list, i === 1).map((g) => ({
        ...g,
        sources: g.sources.map((s) => place.get(s.meeting_id)),
      })),
    );
  },
  fuse: (lists) => retrieve.rrf(lists),
  small: (v) => {
    try {
      return [...embedder.quantizeInt8(Float32Array.from(v))];
    } catch {
      return null;
    }
  },
};

for await (const line of createInterface({ input: process.stdin })) {
  const [rule, ...values] = JSON.parse(line);
  process.stdout.write(
    `\u001e${JSON.stringify((await rules[rule](...values)) ?? null)}\n`,
  );
}
