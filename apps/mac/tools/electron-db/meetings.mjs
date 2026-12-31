// Runs the meeting rules of the Electron app. One JSON line `[rule, ...values]` gives one answer.
import { createInterface } from "node:readline";
import { server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
const merge = await server("meetings/merge.ts");
const { removeRepeatedWords } = await server("meetings/repeat-words.ts");
const labels = await server("meetings/speaker-labels.ts");
const segmenter = await server("meetings/segmenter.ts");
const vad = await server("meetings/vad.ts");
const repair = await server("meetings/track-repair.ts");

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
  segment: (file, turns) => segmenter.segmentWavFile(file, turns),
  speech: vad.attachSpeechSpans,
  mixed: segmenter.isMixedChunk,
  align: (start, words, turns, source) =>
    segmenter.splitAlignedChunk(
      { startMs: start, endMs: 0 },
      words,
      turns,
      source ?? undefined,
    ),
};

for await (const line of createInterface({ input: process.stdin })) {
  const [rule, ...values] = JSON.parse(line);
  process.stdout.write(`${JSON.stringify(rules[rule](...values) ?? null)}\n`);
}
