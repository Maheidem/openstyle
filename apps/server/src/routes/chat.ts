/**
 * The Ask tab routes. Mounted at `/api/chat`.
 *
 * `POST /threads/:id/stream` runs a conversational turn inside an in-memory
 * `ActiveTurnHub` decoupled from the HTTP connection: closing or switching
 * tabs never cancels a turn in flight, and `GET /threads/:id/stream` lets
 * the UI reattach mid-stream. `POST /threads/:id/stop` explicitly stops an
 * active turn (preserving any partial streamed text). `POST /threads/:id/messages`
 * remains available for synchronous JSON callers.
 */

import { zValidator } from "@hono/zod-validator";
import { createAppLogger, errorMessage } from "@openstyle/utils";
import {
  CHAT_QUESTION_MAX_CHARS,
  type ChatCite,
  type ChatMessage,
  type ChatProgress,
  type ChatScope,
  type ChatStreamEvent,
  chatApplyActionSchema,
  chatAskSchema,
  chatCreateThreadSchema,
  chatScopeSchema,
} from "@openstyle/validations";
import { Hono } from "hono";
import { streamSSE } from "hono/streaming";
import { z } from "zod";
import { addAutoAllowFolder, executeChatAction } from "../lib/chat/actions.js";
import {
  ChatGateError,
  checkChatGate,
  runAskTurn,
} from "../lib/chat/engine.js";
import { readChatSettings } from "../lib/chat/settings.js";
import {
  appendMessage,
  countScopeMeetings,
  createThread,
  deleteThread,
  findActionProposal,
  getThread,
  lastWidenOffer,
  listMessages,
  listThreads,
  loadHistoryForPrompt,
  renameThread,
  threadScope,
  updateActionProposalBlock,
} from "../lib/chat/store.js";
import { getDb } from "../lib/db.js";

const log = createAppLogger("chat");

const TURN_DEADLINE_MS = 180_000;

interface ActiveTurn {
  threadId: string;
  user: ChatMessage;
  controller: AbortController;
  progress: ChatProgress;
  text: string;
  cites: ChatCite[];
  finalEvent: ChatStreamEvent | null;
  listeners: Set<(ev: ChatStreamEvent) => void>;
  done: Promise<{ user: ChatMessage; assistant: ChatMessage }>;
}

const activeTurns = new Map<string, ActiveTurn>();
const lastFailure = new Map<string, { reason: string }>();

function startActiveTurn(args: {
  threadId: string;
  scope: ChatScope;
  question: string;
  askedBefore?: ChatMessage | null;
}): ActiveTurn {
  const db = getDb();
  const user =
    args.askedBefore ??
    appendMessage(db, args.threadId, {
      role: "user",
      content: args.question,
    });
  const history = loadHistoryForPrompt(db, args.threadId, user.id);
  const controller = new AbortController();
  const deadline = setTimeout(
    () =>
      controller.abort(new DOMException("Ask turn deadline", "TimeoutError")),
    TURN_DEADLINE_MS,
  );
  const listeners = new Set<(ev: ChatStreamEvent) => void>();

  const turn: ActiveTurn = {
    threadId: args.threadId,
    user,
    controller,
    progress: { stage: "reading", count: null, detail: null },
    text: "",
    cites: [],
    finalEvent: null,
    listeners,
    done: null as never,
  };

  const emit = (ev: ChatStreamEvent) => {
    if (ev.type === "status") {
      turn.progress = {
        stage: ev.stage,
        count: null,
        detail: ev.detail ?? null,
      };
    } else if (ev.type === "sources") {
      turn.cites = ev.cites;
    } else if (ev.type === "delta") {
      turn.text += ev.text;
    } else if (ev.type === "done" || ev.type === "error") {
      turn.finalEvent = ev;
    }
    for (const listener of listeners) {
      listener(ev);
    }
  };

  activeTurns.set(args.threadId, turn);
  lastFailure.delete(args.threadId);

  turn.done = (async () => {
    try {
      const result = await runAskTurn({
        db,
        threadId: args.threadId,
        scope: args.scope,
        question: args.question,
        history,
        signal: controller.signal,
        onEvent: emit,
      });
      const assistant = appendMessage(db, args.threadId, {
        role: "assistant",
        content: result.content,
        blocks: result.blocks,
        cites: result.cites,
        trace: result.trace,
        runId: result.runId,
        modelId: result.modelId,
        provider: result.provider,
        ms: result.ms,
      });
      emit({ type: "done", assistant });
      return { user, assistant };
    } catch (err) {
      const stoppedByUser =
        controller.signal.aborted &&
        (controller.signal.reason as { name?: string } | undefined)?.name ===
          "AbortError";
      if (stoppedByUser) {
        emit({ type: "error", reason: "stopped", message: "Stopped" });
        throw err;
      }
      const msg = errorMessage(err);
      log.warn(`Chat turn failed: ${msg}`);
      lastFailure.set(args.threadId, { reason: "failed" });
      emit({ type: "error", reason: "failed", message: msg });
      throw err;
    } finally {
      clearTimeout(deadline);
      activeTurns.delete(args.threadId);
    }
  })();
  // Prevent unhandled rejection when stream listeners leave early.
  turn.done.catch(() => {});

  return turn;
}

const listQuerySchema = z
  .object({
    meeting_id: z.string().min(1).optional(),
    folder_id: z.string().min(1).optional(),
    all: z.literal("1").optional(),
  })
  .refine(
    (q) =>
      [q.meeting_id, q.folder_id, q.all].filter((v) => v !== undefined)
        .length === 1,
    { message: "Pass exactly one of meeting_id, folder_id and all" },
  );

const renameSchema = z.object({
  title: z.string().trim().min(1).max(200),
});

const streamQuestionSchema = z.object({
  question: z.string().trim().min(1).max(CHAT_QUESTION_MAX_CHARS),
});

function pipeTurnToSse(
  c: Parameters<typeof streamSSE>[0],
  turn: ActiveTurn,
  replay: boolean,
) {
  return streamSSE(c, async (stream) => {
    let closed = false;
    const queue: ChatStreamEvent[] = [];
    let notify: (() => void) | null = null;

    const push = (ev: ChatStreamEvent) => {
      if (closed) return;
      queue.push(ev);
      if (notify) {
        const fn = notify;
        notify = null;
        fn();
      }
    };

    // Capture snapshot + subscribe synchronously before any await so no delta
    // is duplicated or lost.
    const snapCites = turn.cites;
    const snapText = turn.text;
    const snapProgress = turn.progress;
    const snapFinal = turn.finalEvent;
    const hasSnapshot =
      replay ||
      snapCites.length > 0 ||
      snapText.length > 0 ||
      snapFinal !== null ||
      snapProgress.stage !== "reading";

    if (!snapFinal) {
      turn.listeners.add(push);
    }
    stream.onAbort(() => {
      closed = true;
      turn.listeners.delete(push);
      if (notify) {
        const fn = notify;
        notify = null;
        fn();
      }
    });

    const initial: ChatStreamEvent[] = [
      { type: "user", message: turn.user },
      ...(hasSnapshot
        ? [
            {
              type: "status" as const,
              stage: (snapProgress.stage === "reading" ||
              snapProgress.stage === "searching" ||
              snapProgress.stage === "thinking" ||
              snapProgress.stage === "tool"
                ? snapProgress.stage
                : "thinking") as "reading" | "searching" | "thinking" | "tool",
              detail: snapProgress.detail ?? null,
            },
            ...(snapCites.length > 0
              ? [{ type: "sources" as const, cites: snapCites }]
              : []),
            ...(snapText ? [{ type: "delta" as const, text: snapText }] : []),
            ...(snapFinal ? [snapFinal] : []),
          ]
        : []),
    ];

    try {
      let sentFinal = false;
      for (const ev of initial) {
        await stream.writeSSE({ event: ev.type, data: JSON.stringify(ev) });
        if (ev.type === "done" || ev.type === "error") {
          sentFinal = true;
          break;
        }
      }
      while (!closed && !sentFinal) {
        if (queue.length === 0) {
          if (turn.finalEvent) {
            await stream.writeSSE({
              event: turn.finalEvent.type,
              data: JSON.stringify(turn.finalEvent),
            });
            break;
          }
          await new Promise<void>((resolve) => {
            notify = resolve;
          });
          continue;
        }
        const ev = queue.shift()!;
        await stream.writeSSE({ event: ev.type, data: JSON.stringify(ev) });
        if (ev.type === "done" || ev.type === "error") break;
      }
    } finally {
      closed = true;
      turn.listeners.delete(push);
    }
  });
}

const chat = new Hono()
  .get("/threads", zValidator("query", listQuerySchema), (c) => {
    const q = c.req.valid("query");
    const scope = chatScopeSchema.parse(
      q.meeting_id !== undefined
        ? { kind: "meeting", id: q.meeting_id }
        : q.folder_id !== undefined
          ? { kind: "folder", id: q.folder_id }
          : { kind: "all" },
    );
    return c.json({ threads: listThreads(getDb(), scope) });
  })
  .get("/scope-size", zValidator("query", listQuerySchema), (c) => {
    const q = c.req.valid("query");
    const scope =
      q.meeting_id !== undefined
        ? { kind: "meeting" as const, id: q.meeting_id }
        : q.folder_id !== undefined
          ? { kind: "folder" as const, id: q.folder_id }
          : { kind: "all" as const };
    return c.json({ meetings: countScopeMeetings(getDb(), scope) });
  })
  .post("/threads", zValidator("json", chatCreateThreadSchema), (c) => {
    const { scope } = c.req.valid("json");
    const thread = createThread(getDb(), scope);
    if (!thread) return c.json({ error: "Not found" }, 404);
    return c.json({ thread });
  })
  .get("/threads/:id", (c) => {
    const db = getDb();
    const thread = getThread(db, c.req.param("id"));
    if (!thread) return c.json({ error: "Not found" }, 404);
    const active = activeTurns.get(thread.id);
    return c.json({
      thread,
      messages: listMessages(db, thread.id),
      pending: active !== undefined,
      progress: active?.progress ?? null,
      streaming_text: active?.text ?? null,
      streaming_cites: active?.cites ?? [],
      failure: lastFailure.get(thread.id) ?? null,
    });
  })
  .patch("/threads/:id", zValidator("json", renameSchema), (c) => {
    const thread = renameThread(
      getDb(),
      c.req.param("id"),
      c.req.valid("json").title,
    );
    if (!thread) return c.json({ error: "Not found" }, 404);
    return c.json({ thread });
  })
  .delete("/threads/:id", (c) => {
    const id = c.req.param("id");
    if (activeTurns.has(id)) {
      return c.json(
        { error: "A question is still running", reason: "busy" },
        409,
      );
    }
    if (!deleteThread(getDb(), id)) return c.json({ error: "Not found" }, 404);
    lastFailure.delete(id);
    return c.json({ ok: true });
  })
  .post(
    "/threads/:id/stream",
    zValidator("json", streamQuestionSchema),
    async (c) => {
      const db = getDb();
      const thread = getThread(db, c.req.param("id"));
      if (!thread) return c.json({ error: "Not found" }, 404);
      if (!readChatSettings().enabled) {
        return c.json({ error: "The Ask tab is off", reason: "off" }, 409);
      }
      if (activeTurns.has(thread.id)) {
        return c.json(
          { error: "A question is still running", reason: "busy" },
          409,
        );
      }
      try {
        await checkChatGate();
      } catch (err) {
        if (err instanceof ChatGateError) {
          return c.json({ error: err.message, reason: err.reason }, 409);
        }
        return c.json({ error: errorMessage(err), reason: "failed" }, 502);
      }
      const { question } = c.req.valid("json");
      const turn = startActiveTurn({
        threadId: thread.id,
        scope: threadScope(thread),
        question,
      });
      return pipeTurnToSse(c, turn, false);
    },
  )
  .get("/threads/:id/stream", (c) => {
    const db = getDb();
    const thread = getThread(db, c.req.param("id"));
    if (!thread) return c.json({ error: "Not found" }, 404);
    const active = activeTurns.get(thread.id);
    if (!active) return c.body(null, 204);
    return pipeTurnToSse(c, active, true);
  })
  .post("/threads/:id/stop", (c) => {
    const db = getDb();
    const thread = getThread(db, c.req.param("id"));
    if (!thread) return c.json({ error: "Not found" }, 404);
    const active = activeTurns.get(thread.id);
    if (active) {
      active.controller.abort(
        new DOMException("Stopped by user", "AbortError"),
      );
    }
    return c.json({ ok: true });
  })
  .post(
    "/threads/:id/messages",
    zValidator("json", chatAskSchema),
    async (c) => {
      const db = getDb();
      const thread = getThread(db, c.req.param("id"));
      if (!thread) return c.json({ error: "Not found" }, 404);
      if (!readChatSettings().enabled) {
        return c.json({ error: "The Ask tab is off", reason: "off" }, 409);
      }
      if (activeTurns.has(thread.id)) {
        return c.json(
          { error: "A question is still running", reason: "busy" },
          409,
        );
      }
      const body = c.req.valid("json");
      let scope = threadScope(thread);
      let question = body.question ?? "";
      let askedBefore: ChatMessage | null = null;
      if (body.widen) {
        const offer = lastWidenOffer(db, thread.id, true);
        if (!offer) {
          return c.json(
            {
              error: "The last answer offers no wider search",
              reason: "widen_not_offered",
            },
            409,
          );
        }
        question = offer.user.content;
        askedBefore = offer.user;
        scope = offer.scope;
      }
      try {
        await checkChatGate();
      } catch (err) {
        if (err instanceof ChatGateError) {
          return c.json({ error: err.message, reason: err.reason }, 409);
        }
        log.warn(`Chat gate failed: ${errorMessage(err)}`);
        return c.json({ error: errorMessage(err), reason: "failed" }, 502);
      }
      try {
        const turn = startActiveTurn({
          threadId: thread.id,
          scope,
          question,
          askedBefore,
        });
        const reply = await turn.done;
        return c.json(reply);
      } catch (err) {
        return c.json({ error: errorMessage(err), reason: "failed" }, 502);
      }
    },
  )
  .post(
    "/threads/:id/actions/:actionId/apply",
    zValidator("json", chatApplyActionSchema),
    (c) => {
      const db = getDb();
      const thread = getThread(db, c.req.param("id"));
      if (!thread) return c.json({ error: "Not found" }, 404);
      const actionId = c.req.param("actionId");
      const found = findActionProposal(db, thread.id, actionId);
      if (!found) return c.json({ error: "Action proposal not found" }, 404);

      const { always_allow_folder } = c.req.valid("json");
      if (found.proposal.status === "dismissed") {
        return c.json(
          { error: "This proposal was dismissed", reason: "already_dismissed" },
          409,
        );
      }
      if (always_allow_folder && found.proposal.project_folder_id) {
        addAutoAllowFolder(db, found.proposal.project_folder_id);
      }
      if (found.proposal.status === "applied") {
        return c.json({ ok: true, message: found.message });
      }

      try {
        executeChatAction(db, found.proposal);
        const updated =
          updateActionProposalBlock(db, thread.id, actionId, {
            status: "applied",
            error: null,
          }) ?? found.message;
        return c.json({ ok: true, message: updated });
      } catch (err) {
        const msg = errorMessage(err);
        const updated =
          updateActionProposalBlock(db, thread.id, actionId, {
            status: "failed",
            error: msg,
          }) ?? found.message;
        return c.json(
          { error: msg, reason: "action_failed", message: updated },
          409,
        );
      }
    },
  )
  .post("/threads/:id/actions/:actionId/dismiss", (c) => {
    const db = getDb();
    const thread = getThread(db, c.req.param("id"));
    if (!thread) return c.json({ error: "Not found" }, 404);
    const actionId = c.req.param("actionId");
    const found = findActionProposal(db, thread.id, actionId);
    if (!found) return c.json({ error: "Action proposal not found" }, 404);
    if (found.proposal.status === "applied") {
      return c.json(
        {
          error: "This proposal has already been applied",
          reason: "already_applied",
        },
        409,
      );
    }
    const updated =
      updateActionProposalBlock(db, thread.id, actionId, {
        status: "dismissed",
      }) ?? found.message;
    return c.json({ ok: true, message: updated });
  });

export default chat;
