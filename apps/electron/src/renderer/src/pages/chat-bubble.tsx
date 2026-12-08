import type {
  ChatCite,
  ChatMessage,
  ChatScope,
  ChatStreamEvent,
} from "@openstyle/validations";
import {
  Message,
  MessageContent,
} from "@renderer/components/ai-elements/message";
import { Button } from "@renderer/components/ui/button";
import { Textarea } from "@renderer/components/ui/textarea";
import { cn } from "@renderer/lib/utils";
import type { ChatBubbleShown } from "@shared/chat-bubble";
import { MessageSquareText, Square, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AskRequestError,
  applyChatAction,
  createThread,
  dismissChatAction,
  postQuestion,
  stopTurn,
  streamQuestion,
} from "./meetings/ask-api";
import {
  type ActionCardHandlers,
  AskAnswer,
  type CiteActions,
  type ClarifyActions,
  StreamingAnswer,
} from "./meetings/ask-blocks";
import {
  ASK_WARMING_AFTER_MS,
  askErrorView,
  checkQuestion,
  citeTarget,
  clarifyAnywayTurn,
  progressKey,
  widenedScope,
  widerOffer,
} from "./meetings/ask-model";
import { useMeetingsList } from "./meetings/ask-scope";
import { useMeetingFolders } from "./meetings/folders-data";
import { widerScope } from "./meetings/folders-model";

const EMPTY = { thread: null, question: null, answer: null } as const;

export default function ChatBubblePage(): React.JSX.Element {
  const { t } = useTranslation();
  const rootRef = useRef<HTMLElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  const [scope, setScope] = useState<ChatScope>({ kind: "all" });
  const [threadId, setThreadId] = useState<string | null>(EMPTY.thread);
  const [threadScope, setThreadScope] = useState<ChatScope>({ kind: "all" });
  const [question, setQuestion] = useState<string | null>(EMPTY.question);
  const [answer, setAnswer] = useState<ChatMessage | null>(EMPTY.answer);
  const [streamText, setStreamText] = useState("");
  const [streamCites, setStreamCites] = useState<ChatCite[]>([]);
  const [streamStage, setStreamStage] = useState<
    "reading" | "searching" | "thinking" | "tool"
  >("reading");
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [slow, setSlow] = useState(false);
  const [errorKey, setErrorKey] = useState<string | null>(null);

  const { data: folders = [] } = useMeetingFolders(true);
  const { data: meetings = [] } = useMeetingsList();

  const appliedOpen = useRef(0);
  useEffect(() => {
    const apply = (shown: ChatBubbleShown): void => {
      if (shown.openCount <= appliedOpen.current) return;
      appliedOpen.current = shown.openCount;
      setScope(shown.scope);
      setThreadScope(shown.scope);
      setThreadId(EMPTY.thread);
      setQuestion(EMPTY.question);
      setAnswer(EMPTY.answer);
      setStreamText("");
      setStreamCites([]);
      setInput("");
      setBusy(false);
      setErrorKey(null);
      requestAnimationFrame(() => inputRef.current?.focus());
    };
    const off = window.api.onChatBubbleShown(apply);
    void window.api.getChatBubbleState().then((shown) => {
      if (shown) apply(shown);
    });
    return off;
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        e.preventDefault();
        window.api.hideChatBubble();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    const { documentElement: html, body } = document;
    const before = [html.style.overflow, body.style.overflow];
    html.style.overflow = "hidden";
    body.style.overflow = "hidden";
    return () => {
      html.style.overflow = before[0] ?? "";
      body.style.overflow = before[1] ?? "";
    };
  }, []);

  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;
    const report = (): void =>
      window.api.setChatBubbleHeight(root.getBoundingClientRect().height + 24);
    const observer = new ResizeObserver(report);
    observer.observe(root);
    report();
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    setSlow(false);
    if (!busy) return;
    const timer = setTimeout(() => setSlow(true), ASK_WARMING_AFTER_MS);
    return () => clearTimeout(timer);
  }, [busy]);

  const folderName = useCallback(
    (id: string) => folders.find((f) => f.id === id)?.name ?? null,
    [folders],
  );
  const untitled = t("meetings.ask.untitled");
  const nameOf = (s: ChatScope): string => {
    if (s.kind === "all") return t("ask.bubble.everything");
    if (s.kind === "folder") return folderName(s.id) ?? "";
    return meetings.find((m) => m.id === s.id)?.title?.trim() || untitled;
  };
  const wider = widerScope(scope, meetings, folders);

  const fail = (err: unknown): void => {
    const view = askErrorView(
      err instanceof AskRequestError ? err.status : null,
      err instanceof AskRequestError ? err.reason : null,
    );
    setErrorKey(view.key);
  };

  const send = async (raw: string, anyway = false): Promise<void> => {
    const check = checkQuestion(raw);
    if (!check.ok || busy) return;
    setErrorKey(null);
    setBusy(true);
    setQuestion(check.text);
    setAnswer(null);
    setStreamText("");
    setStreamCites([]);
    setStreamStage("reading");
    setInput("");
    try {
      let id = threadId;
      if (id === null) {
        const thread = await createThread(scope);
        id = thread.id;
        setThreadId(id);
        setThreadScope(scope);
      }
      if (anyway) {
        const reply = await postQuestion(id, clarifyAnywayTurn(check.text));
        setAnswer(reply.assistant);
      } else {
        await streamQuestion(id, check.text, (ev: ChatStreamEvent) => {
          if (ev.type === "status") {
            setStreamStage(ev.stage);
          } else if (ev.type === "sources") {
            setStreamCites(ev.cites);
          } else if (ev.type === "delta") {
            setStreamText((prev) => prev + ev.text);
          } else if (ev.type === "done") {
            setAnswer(ev.assistant);
            setStreamText("");
          } else if (ev.type === "error") {
            setStreamText("");
            if (ev.reason !== "stopped") {
              setErrorKey(askErrorView(null, ev.reason).key);
            }
          }
        });
      }
    } catch (err) {
      fail(err);
    } finally {
      setBusy(false);
    }
  };

  const widenAnswer = async (): Promise<void> => {
    if (threadId === null || busy) return;
    setErrorKey(null);
    setBusy(true);
    try {
      const reply = await postQuestion(threadId, { widen: true });
      setAnswer(reply.assistant);
    } catch (err) {
      fail(err);
    } finally {
      setBusy(false);
    }
  };

  const actions: CiteActions = {
    showTitle: threadScope.kind !== "meeting",
    resolve: (cite) => citeTarget(cite, null, null),
    open: (target) => {
      if (target.kind === "meeting") {
        window.api.openChatBubbleCite(target.meetingId, target.startMs);
      }
    },
  };

  const scopeNote = (): string | null => {
    if (!answer) return null;
    const used = widenedScope(answer, threadScope);
    if (!used) return null;
    return used.kind === "all"
      ? t("meetings.ask.searchedEverything")
      : t("meetings.ask.searchedFolder", { name: nameOf(used) });
  };

  const clarifyActions: ClarifyActions = {
    pick: (ask) => void send(ask),
    anyway: () => {
      if (question) void send(question, true);
    },
  };

  const [busyActionId, setBusyActionId] = useState<string | null>(null);
  const actionHandlers: ActionCardHandlers | undefined = threadId
    ? {
        busyActionId,
        apply: (actionId, opts) => {
          const targetThreadId = threadId;
          setBusyActionId(actionId);
          void applyChatAction(targetThreadId, actionId, opts)
            .then((res) => {
              setAnswer(res.message);
            })
            .catch(() => {})
            .finally(() => {
              setBusyActionId((prev) => (prev === actionId ? null : prev));
            });
        },
        dismiss: (actionId) => {
          const targetThreadId = threadId;
          setBusyActionId(actionId);
          void dismissChatAction(targetThreadId, actionId)
            .then((updated) => {
              setAnswer(updated);
            })
            .catch(() => {})
            .finally(() => {
              setBusyActionId((prev) => (prev === actionId ? null : prev));
            });
        },
      }
    : undefined;

  const step = progressKey({ stage: streamStage, count: null });
  const statusText = step
    ? t(step.key, { count: step.count, ...step.vars })
    : slow
      ? t("meetings.ask.warming")
      : t("meetings.ask.thinking");

  const check = checkQuestion(input);
  const canWiden = !busy && answer !== null && widerOffer(answer) !== null;

  return (
    <main
      ref={rootRef}
      role="dialog"
      aria-modal="true"
      aria-label={t("ask.bubble.label")}
      data-testid="chat-bubble"
      data-scope={scope.kind === "all" ? "all" : `${scope.kind}:${scope.id}`}
      className="border-border bg-card text-card-foreground m-3 flex flex-col gap-3 overflow-hidden rounded-[14px] border p-3 shadow-(--shadow-card)"
    >
      <header className="flex items-center gap-2">
        <MessageSquareText
          className="text-muted-foreground size-4 shrink-0"
          aria-hidden="true"
        />
        <p
          className="m-0 min-w-0 flex-1 truncate text-[12.5px] font-medium"
          data-testid="chat-bubble-scope"
          title={nameOf(scope)}
        >
          {t("ask.bubble.scopeIn", { name: nameOf(scope) })}
        </p>
        {wider && threadId === null && (
          <Button
            variant="outline"
            size="xs"
            onClick={() => setScope(wider)}
            disabled={busy}
            data-testid="chat-bubble-widen"
          >
            {wider.kind === "all"
              ? t("ask.bubble.widenEverything")
              : t("ask.bubble.widenFolder", { name: nameOf(wider) })}
          </Button>
        )}
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label={t("ask.bubble.close")}
          onClick={() => window.api.hideChatBubble()}
          data-testid="chat-bubble-close"
        >
          <X />
        </Button>
      </header>

      <Textarea
        ref={inputRef}
        value={input}
        rows={1}
        autoFocus
        disabled={busy}
        placeholder={t("ask.bubble.placeholder", { name: nameOf(scope) })}
        aria-label={t("meetings.ask.inputLabel")}
        className="min-h-10 max-h-28 resize-none text-[13px]"
        onChange={(e) => setInput(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            void send(input);
          }
        }}
        data-testid="chat-bubble-input"
      />

      <div
        role="status"
        aria-live="polite"
        className={cn(
          "text-muted-foreground text-[12px]",
          (!busy || streamText.length > 0) && "sr-only",
        )}
        data-testid="chat-bubble-status"
      >
        {busy && statusText}
      </div>

      {question !== null && (
        <Message from="user" data-testid="chat-bubble-question">
          <MessageContent from="user" className="px-3 py-1.5 text-[12px]">
            {question}
          </MessageContent>
        </Message>
      )}

      {errorKey && (
        <p
          className="text-destructive m-0 text-[12px]"
          role="alert"
          data-testid="chat-bubble-error"
          data-error={errorKey}
        >
          {t(`meetings.ask.${errorKey}`)}
        </p>
      )}

      {(busy && streamText) || answer ? (
        <div
          className="max-h-64 overflow-y-auto pr-1 text-[12.5px] leading-snug"
          data-testid="chat-bubble-answer"
        >
          {busy && streamText ? (
            <StreamingAnswer
              text={streamText}
              cites={streamCites}
              actions={actions}
              statusText={statusText}
            />
          ) : (
            answer && (
              <AskAnswer
                message={answer}
                actions={actions}
                scopeNote={scopeNote()}
                {...(actionHandlers ? { onAction: actionHandlers } : {})}
                {...(canWiden ? { onWiden: () => void widenAnswer() } : {})}
                {...(!busy ? { onClarify: clarifyActions } : {})}
              />
            )
          )}
        </div>
      ) : null}

      <footer className="flex items-center gap-2">
        <span className="text-muted-foreground min-w-0 flex-1 text-[11px]">
          {t("ask.bubble.hint")}
        </span>
        <Button
          variant="outline"
          size="sm"
          disabled={threadId === null}
          onClick={() =>
            threadId && window.api.openChatBubbleThreadInAsk(threadId)
          }
          data-testid="chat-bubble-open-in-ask"
        >
          {t("ask.bubble.openInAsk")}
        </Button>
        {busy ? (
          <Button
            variant="outline"
            size="sm"
            disabled={!threadId}
            onClick={() => threadId && void stopTurn(threadId)}
            data-testid="chat-bubble-stop"
          >
            <Square className="size-3 fill-current" aria-hidden="true" />
            {t("meetings.ask.stop")}
          </Button>
        ) : (
          <Button
            size="sm"
            disabled={!check.ok}
            onClick={() => void send(input)}
            data-testid="chat-bubble-send"
          >
            {t("meetings.ask.send")}
          </Button>
        )}
      </footer>
    </main>
  );
}
