// Runs the text rules of the Electron app for the Rust tests (openstyle-providers/tests/parity.rs).
//
//   node parity.mjs corpus     the texts of the TypeScript tests of these rules, as JSON
//   node parity.mjs < cases    one JSON array for each line: [rule, …arguments]. One result for each.
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { repo, server } from "./source.mjs";

if (process.argv[2] === "corpus") {
  const files = [
    "apps/server/tests/dictation-stages.test.ts",
    "apps/server/tests/dictation-pipeline.test.ts",
    "apps/server/tests/dictation-vocab-leak.test.ts",
    "apps/server/tests/short-dictation.test.ts",
    "packages/stt/src/text.test.ts",
    "packages/stt/src/asr-bias.test.ts",
  ];
  const texts = new Set();
  for (const file of files) {
    const source = readFileSync(`${repo}/${file}`, "utf8");
    for (const [literal] of source.matchAll(/"(?:[^"\\\n]|\\.)+"/g))
      try {
        texts.add(JSON.parse(literal));
      } catch {
        // A JavaScript escape that is not JSON.
      }
  }
  console.log(JSON.stringify([...texts]));
  process.exit();
}

const text = await import(`${repo}/packages/stt/src/index.ts`);
const shared = await import(`${repo}/packages/validations/src/index.ts`);
const fixes = await server("fixes.ts");
const language = await server("language.ts");
const mlx = await server("mlx-asr/language.ts");
const bias = await server("vocabulary-bias.ts");
const serverModels = await server("server-models.ts");
const validators = await server("setting-validators.ts");
const budget = await server("llm/token-budget.ts");
const { joinCleanedPieces } = await server("post-process.ts");
const editor = await server("editor/prompts.ts");
const { getRewritePromptContext } = await server("editor/rewrite-context.ts");
const stage = await server("dictation/prompts.ts");
const { resolveDictationLanguage } = await server("dictation/language.ts");
const { lostTokens } = await server("dictation/guard.ts");
const { contactInfo } = await server("dictation/stages/contact.ts");
const { spokenNumbers } = await server("dictation/stages/numbers.ts");
const layout = await server("dictation/stages/layout.ts");
const lists = await server("dictation/stages/structure.ts");
const { runDictationPipeline } = await server("dictation/pipeline.ts");

/** A model with a fixed rule. The Rust test has the same one. */
const model = async ({ stage: name, input }) => {
  const words = input.split(" ");
  if (input.length % 7 === 0) return { text: null };
  if (name === "cleanup") return { text: `${input}.` };
  if (input.length % 3 === 0) return { text: words.slice(1).join(" ") };
  return { text: words.join("  ") };
};
const toneOptions = (t) => ({
  destination: t.target,
  personalSurface: t.discord ? "discord" : null,
  personalTone: t.personal,
  workTone: t.work,
  emailTone: t.email,
  overallTone: t.overall,
});

const rules = {
  sanitize: text.sanitizeTranscriptText,
  collapse: text.collapseAsrLineBreaks,
  normalize: text.normalizeText,
  strip_leak: text.stripVocabLeak,
  is_leak: text.isVocabLeak,
  fixes: fixes.countFixes,
  stored_languages: shared.parseStoredLanguageList,
  effective: language.resolveLanguageOverride,
  pinned: language.pinnedLanguage,
  iso: (v) => language.toIsoLanguage(v) ?? null,
  for_mlx: (model, l) => mlx.resolveMlxLanguage(model, l) ?? null,
  bias: (provider, terms) =>
    bias.buildAsrVocabularyBias(provider, "m", terms)?.text ?? null,
  combine: bias.combinePrompt,
  sent_terms: (t) =>
    bias.vocabularyBiasTerms(t === null ? null : { kind: "prompt", text: t }),
  server_base: (a) => `${shared.normalizeOmlxRoot(a)}/v1`,
  server_key: shared.serverKey,
  kind: serverModels.kindFromName,
  setting: validators.validateSetting,
  app_rules: shared.parseCleanupAppAssignments,
  hint: (provider, model, terms, live, notes) =>
    bias.buildAsrVocabularyBias(provider, model, terms, live, notes),
  estimate: budget.estimatePromptTokens,
  answer: text.maxOutputTokensForCleanup,
  split: (t, max) =>
    budget.splitTextToFit(t, (p) => budget.estimatePromptTokens(p) <= max),
  join: (parts, cleaned) =>
    joinCleanedPieces(
      parts,
      cleaned.map((c, i) => ({ cleaned: c ?? parts[i] })),
    ).cleaned,
  language_of: (t, l) => {
    const r = resolveDictationLanguage(t, l);
    return [r.rules, r.llm];
  },
  contact: contactInfo,
  numbers: spokenNumbers,
  light: layout.lightFormat,
  markers: layout.listMarkers,
  contact_end: layout.contactEnd,
  fragments: layout.fragments,
  lost: lostTokens,
  lines: (t, l) => Object.values(lists.splitLineCommands(t, l)),
  join_parts: lists.joinParts,
  counted: (t, l) => lists.splitCountedList(t, l),
  format_list: lists.formatCountedList,
  target: (context, setting) => {
    const r = getRewritePromptContext(
      context,
      shared.parseCleanupAppAssignments(setting),
    );
    return [r.destination, r.personalSurface === "discord"];
  },
  cleanup_prompt: stage.cleanupStagePrompt,
  polish_prompt: stage.polishStagePrompt,
  tone_prompt: (t, l, options) => {
    const tone = editor.resolveToneStage(toneOptions(options));
    return tone && stage.toneStagePrompt(t, l, tone);
  },
  custom_prompt: (t, own, l, options) =>
    editor.buildRewritePrompt(t, {
      languages: l,
      intensity: "custom",
      customPrompt: own ?? undefined,
      ...toneOptions(options),
    }),
  pipeline: async (raw, intensity, languages, options) => {
    const tone = editor.resolveToneStage(toneOptions(options));
    return (
      await runDictationPipeline({ raw, intensity, languages, tone }, model)
    ).text;
  },
};

for await (const line of createInterface({ input: process.stdin })) {
  const [rule, ...values] = JSON.parse(line);
  process.stdout.write(`${JSON.stringify(await rules[rule](...values))}\n`);
}
