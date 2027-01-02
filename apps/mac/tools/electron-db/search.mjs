// The search of the Electron app, for the tests of openstyle-core, with a false model. All data is fictional.
//
//   node search.mjs <file> index              makes the index of all meetings
//   node search.mjs <file> ask < questions    what it finds, one JSON line for each
//   node search.mjs <file> memory < meetings  what a summary reads of earlier meetings
//   node search.mjs <file> context < questions  what Ask reads before it answers
//   node search.mjs <file> changes < questions  what Ask does with some proposals of a model
//   node search.mjs <file> tools < questions    what the tools of Ask give a model
//   node search.mjs <file> answers < questions  whole conversations with the false server of the questions
//
// The environment gives the false programs and the folder of the models.
import { readFileSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve, sep } from "node:path";
import { server, vec0 } from "./source.mjs";

const [path, mode] = process.argv.slice(2);
const folder = realpathSync(dirname(resolve(path)));
if (!folder.startsWith(realpathSync(tmpdir()) + sep))
  throw new Error("The database must be in the temporary folder.");

process.env.OPENSTYLE_DB_PATH = path;
process.env.OPENSTYLE_SQLITE_VEC_PATH = vec0;
const { getDb, closeDb } = await server("db.ts");
const { indexMeeting } = await server("search/indexer.ts");
const { retrieve, hitText } = await server("search/retrieve.ts");
const { stopMlxEmbedWorker } = await server("mlx-embed/server.ts");
const { stopMlxRerankWorker } = await server("mlx-rerank/server.ts");
const db = getDb();
const say = (value) => console.log(`\u001e${JSON.stringify(value)}`);

if (mode === "index") {
  for (const { id } of db.prepare("SELECT id FROM meetings ORDER BY id").all())
    say([id, await indexMeeting(id)]);
} else if (mode === "context") {
  const { buildAskContext } = await server("chat/context-builder.ts");
  const { chatProfile } = await server("chat/profile.ts");
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
    const { scope, question, before, model, now } = JSON.parse(line);
    const context = await buildAskContext({
      db,
      scope,
      question,
      history: before.map(([role, content]) => ({ role, content, blocks: [] })),
      profile: chatProfile(model),
      now,
      signal: new AbortController().signal,
    });
    say({
      heading: context.scopeHeading,
      fixed: context.staticContext,
      found: context.dynamicContext,
      cites: context.sources.allCites(),
      turns: [...context.sources.segments.entries()].map(([label, all]) => [
        label,
        all.map((s) => [s.startMs, s.text]),
      ]),
      steps: context.steps.map(({ name, rows, note }) => [name, rows, note]),
    });
  }
} else if (mode === "changes") {
  const actions = await server("chat/actions.ts");
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
    const { scope, question, raw, apply } = JSON.parse(line);
    const targets = actions.buildActionRegistry(db, scope, question);
    const text = actions.formatActionContext(targets, { agentic: true });
    const all = raw.map((one) => {
      const found = actions.resolveRawActionProposal(one, targets, db, scope);
      if (!found.ok) return found.error;
      if (!apply) return found.proposal;
      try {
        actions.executeChatAction(db, found.proposal);
        return true;
      } catch {
        return false;
      }
    });
    say([text, all]);
  }
} else if (mode === "tools") {
  const { createAskTools } = await server("chat/chat-tools.ts");
  const { SourceMap } = await server("chat/types.ts");
  const { buildActionRegistry } = await server("chat/actions.ts");
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
    const { scope, question, calls } = JSON.parse(line);
    const sources = new SourceMap();
    const steps = [];
    const proposals = [];
    const tools = createAskTools({
      db,
      scope,
      sources,
      signal: new AbortController().signal,
      steps,
      actionRegistry: buildActionRegistry(db, scope, question),
      collectedProposals: proposals,
    });
    const texts = [];
    for (const [name, input] of calls) {
      const valid = tools[name].inputSchema.parse(input);
      texts.push(await tools[name].execute(valid));
    }
    say({
      texts,
      steps: steps.map(({ name, rows, note }) => [name, rows, note]),
      cites: sources.allCites(),
      proposed: proposals.map((p) => p.summary),
    });
  }
} else if (mode === "answers") {
  const { runAskTurn } = await server("chat/engine.ts");
  const store = await server("chat/store.ts");
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
    const { scope, questions, now, before = [] } = JSON.parse(line);
    const thread = store.createThread(db, scope);
    for (const [role, content] of before)
      store.appendMessage(db, thread.id, { role, content });
    const events = [];
    for (const question of questions) {
      const user = store.appendMessage(db, thread.id, {
        role: "user",
        content: question,
      });
      const live = { text: "", stages: [] };
      try {
        const done = await runAskTurn({
          db,
          threadId: thread.id,
          scope,
          question,
          history: store.loadHistoryForPrompt(db, thread.id, user.id),
          signal: new AbortController().signal,
          ...(now ? { now } : {}),
          onEvent: (e) => {
            if (e.type === "delta") live.text += e.text;
          },
        });
        store.appendMessage(db, thread.id, { role: "assistant", ...done });
      } catch (error) {
        live.error = error.message;
      }
      events.push(live);
    }
    say({
      title: store.getThread(db, thread.id).title,
      live: events,
      messages: store.listMessages(db, thread.id),
    });
  }
} else if (mode === "memory") {
  const { loadFolderMemory } = await server(
    "meetings/workflow/folder-memory.ts",
  );
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean))
    say(await loadFolderMemory(db, JSON.parse(line)));
} else {
  for (const line of readFileSync(0, "utf8").split("\n").filter(Boolean)) {
    const found = await retrieve(JSON.parse(line));
    if (found.status !== "ok") throw new Error(JSON.stringify(found));
    say(
      found.hits.map((h) => [
        h.meetingId,
        h.ordinal,
        h.kind,
        h.startMs,
        h.score,
        h.rerankScore ?? null,
        hitText(h, 400),
      ]),
    );
  }
}
await stopMlxEmbedWorker();
await stopMlxRerankWorker();
closeDb();
// A long answer is still on its way.
process.stdout.write("", () => process.exit());
