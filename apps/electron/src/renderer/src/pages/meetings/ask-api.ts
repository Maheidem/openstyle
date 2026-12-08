/**
 * The requests of the Ask surfaces (the meeting and folder tabs, the Ask page
 * and the bubble). Supports both SSE streaming (`/stream`, `/stop`) and
 * standard thread queries.
 */
import type {
  ChatAskReply,
  ChatMessage,
  ChatScope,
  ChatStreamEvent,
  ChatThread,
  ChatThreadDetail,
} from "@openstyle/validations";
import { apiFetch, getClient } from "@renderer/lib/api";
import type { AskTurn } from "./ask-model";

export class AskRequestError extends Error {
  constructor(
    readonly status: number | null,
    readonly reason: string | null,
  ) {
    super("ask request failed");
  }
}

async function failureOf(res: Response): Promise<AskRequestError> {
  let reason: string | null = null;
  try {
    const body = (await res.json()) as { reason?: unknown };
    if (typeof body.reason === "string") reason = body.reason;
  } catch {
    // No JSON body. The status alone decides.
  }
  return new AskRequestError(res.status, reason);
}

export async function fetchThreads(scope: ChatScope): Promise<ChatThread[]> {
  const query =
    scope.kind === "meeting"
      ? { meeting_id: scope.id }
      : scope.kind === "folder"
        ? { folder_id: scope.id }
        : { all: "1" as const };
  const res = await getClient().api.chat.threads.$get({ query });
  if (!res.ok) throw await failureOf(res);
  const body: unknown = await res.json();
  return (body as { threads: ChatThread[] }).threads;
}

/** How many meetings the scope covers. */
export async function fetchScopeSize(scope: ChatScope): Promise<number> {
  const query =
    scope.kind === "meeting"
      ? { meeting_id: scope.id }
      : scope.kind === "folder"
        ? { folder_id: scope.id }
        : { all: "1" as const };
  const res = await getClient().api.chat["scope-size"].$get({ query });
  if (!res.ok) throw await failureOf(res);
  const body: unknown = await res.json();
  return (body as { meetings: number }).meetings;
}

export async function fetchThread(id: string): Promise<ChatThreadDetail> {
  const res = await getClient().api.chat.threads[":id"].$get({
    param: { id },
  });
  if (!res.ok) throw await failureOf(res);
  const body: unknown = await res.json();
  return body as ChatThreadDetail;
}

export async function createThread(scope: ChatScope): Promise<ChatThread> {
  const res = await getClient().api.chat.threads.$post({ json: { scope } });
  if (!res.ok) throw await failureOf(res);
  const body: unknown = await res.json();
  return (body as { thread: ChatThread }).thread;
}

export async function renameThread(
  id: string,
  title: string,
): Promise<ChatThread> {
  const res = await getClient().api.chat.threads[":id"].$patch({
    param: { id },
    json: { title },
  });
  if (!res.ok) throw await failureOf(res);
  const body: unknown = await res.json();
  return (body as { thread: ChatThread }).thread;
}

export async function deleteThread(id: string): Promise<void> {
  const res = await getClient().api.chat.threads[":id"].$delete({
    param: { id },
  });
  if (!res.ok) throw await failureOf(res);
}

export async function postQuestion(
  threadId: string,
  turn: AskTurn | { widen: true },
): Promise<ChatAskReply> {
  const res = await getClient().api.chat.threads[":id"].messages.$post({
    param: { id: threadId },
    json: turn,
  });
  if (!res.ok) throw await failureOf(res);
  const body: unknown = await res.json();
  return body as ChatAskReply;
}

async function consumeSse(
  res: Response,
  onEvent: (event: ChatStreamEvent) => void,
): Promise<void> {
  if (!res.body) return;
  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let dataLines: string[] = [];

  const flushEvent = () => {
    if (dataLines.length === 0) return;
    const raw = dataLines.join("\n").trim();
    dataLines = [];
    if (!raw || raw === "[DONE]") return;
    try {
      const parsed = JSON.parse(raw) as ChatStreamEvent;
      onEvent(parsed);
    } catch {
      // Ignore malformed SSE frames.
    }
  };

  while (true) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let nl = buffer.indexOf("\n");
    while (nl >= 0) {
      const line = buffer.slice(0, nl).replace(/\r$/, "");
      buffer = buffer.slice(nl + 1);
      if (line === "") {
        flushEvent();
      } else if (line.startsWith("data:")) {
        dataLines.push(line.slice(5).trimStart());
      }
      nl = buffer.indexOf("\n");
    }
  }
  if (buffer.trim()) {
    const tail = buffer.replace(/\r$/, "");
    if (tail.startsWith("data:")) dataLines.push(tail.slice(5).trimStart());
  }
  flushEvent();
}

export async function streamQuestion(
  threadId: string,
  question: string,
  onEvent: (event: ChatStreamEvent) => void,
  signal?: AbortSignal,
): Promise<void> {
  const res = await apiFetch(
    `/api/chat/threads/${encodeURIComponent(threadId)}/stream`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Accept: "text/event-stream",
      },
      body: JSON.stringify({ question }),
      ...(signal ? { signal } : {}),
    },
  );
  if (!res.ok) throw await failureOf(res);
  await consumeSse(res, onEvent);
}

/** Reattach to an in-flight turn's SSE stream. Returns false if none is running (204). */
export async function attachStream(
  threadId: string,
  onEvent: (event: ChatStreamEvent) => void,
  signal?: AbortSignal,
): Promise<boolean> {
  const res = await apiFetch(
    `/api/chat/threads/${encodeURIComponent(threadId)}/stream`,
    {
      method: "GET",
      headers: { Accept: "text/event-stream" },
      ...(signal ? { signal } : {}),
    },
  );
  if (res.status === 204) return false;
  if (!res.ok) throw await failureOf(res);
  await consumeSse(res, onEvent);
  return true;
}

export async function stopTurn(threadId: string): Promise<void> {
  await apiFetch(`/api/chat/threads/${encodeURIComponent(threadId)}/stop`, {
    method: "POST",
  });
}

export async function applyChatAction(
  threadId: string,
  actionId: string,
  opts?: { alwaysAllowFolder?: boolean },
): Promise<{ ok: boolean; message: ChatMessage; error?: string }> {
  const res = await apiFetch(
    `/api/chat/threads/${encodeURIComponent(threadId)}/actions/${encodeURIComponent(actionId)}/apply`,
    {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        always_allow_folder: Boolean(opts?.alwaysAllowFolder),
      }),
    },
  );
  if (res.status === 409) {
    try {
      const body = (await res.json()) as {
        message?: ChatMessage;
        error?: string;
        reason?: string;
      };
      if (body.message) {
        return {
          ok: false,
          message: body.message,
          ...(body.error ? { error: body.error } : {}),
        };
      }
      throw new AskRequestError(res.status, body.reason ?? null);
    } catch (err) {
      if (err instanceof AskRequestError) throw err;
    }
  }
  if (!res.ok) throw await failureOf(res);
  const body = (await res.json()) as { ok: boolean; message: ChatMessage };
  return { ok: body.ok, message: body.message };
}

export async function dismissChatAction(
  threadId: string,
  actionId: string,
): Promise<ChatMessage> {
  const res = await apiFetch(
    `/api/chat/threads/${encodeURIComponent(threadId)}/actions/${encodeURIComponent(actionId)}/dismiss`,
    {
      method: "POST",
    },
  );
  if (!res.ok) throw await failureOf(res);
  const body = (await res.json()) as { ok: boolean; message: ChatMessage };
  return body.message;
}
