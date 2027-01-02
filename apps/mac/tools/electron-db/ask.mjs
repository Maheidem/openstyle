// Runs the rules of Ask in the Electron app. One JSON line `[rule, ...values]` gives one answer after U+001E, as in
// meetings.mjs.
import { createInterface } from "node:readline";
import { server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
const { SourceMap } = await server("chat/types.ts");
const cites = await server("chat/citations.ts");
const dates = await server("chat/dates.ts");
const { chatProfile } = await server("chat/profile.ts");
const actions = await server("chat/actions.ts");
const { buildChatSystemPrompt } = await server("chat/prompts.ts");

const sources = (all) => {
  const map = new SourceMap();
  for (const { turns, ...source } of all) {
    const { label } = map.add(source);
    if (turns)
      map.segments.set(
        label,
        turns.map(([startMs, text]) => ({ startMs, text })),
      );
  }
  return map;
};
const rules = {
  cites: (answer, all) => {
    const clean = cites.extractAndSanitizeCitations(answer, sources(all));
    return [clean.markdown, clean.cites];
  },
  simple: (text) => cites.normalizeForMatch(text),
  dates: (text, now) => {
    const { dateFrom, dateTo } = dates.parseDates(text, now);
    return dateFrom && [dateFrom, dateTo];
  },
  asks: (question, before) =>
    actions.detectActionIntent(
      question,
      before.map(([content, proposes]) => ({
        content,
        blocks: proposes ? [{ kind: "action_proposal" }] : [],
      })),
    ),
  split: (answer) => actions.extractActionProposals(answer, null).cleanedText,
  curtain: (parts) => {
    const filter = actions.createActionFenceFilter();
    return [...parts.map((part) => filter.push(part)), filter.flush()];
  },
  range: (from, to) => {
    const range = dates.isoToRange(from, to);
    return range && [range.fromMs, range.toMs];
  },
  profile: (modelId, isLocal, contextWindow) => {
    const { mode, ...rest } = chatProfile({ modelId, isLocal, contextWindow });
    return rest;
  },
  prompt: (todayIso, scopeHeading, staticContext, agentic, hasActions) =>
    buildChatSystemPrompt({
      todayIso,
      scopeHeading,
      staticContext,
      agentic,
      hasActions,
    }),
};
for await (const line of createInterface({ input: process.stdin })) {
  const [rule, ...values] = JSON.parse(line);
  process.stdout.write(`\u001e${JSON.stringify(rules[rule](...values))}\n`);
}
