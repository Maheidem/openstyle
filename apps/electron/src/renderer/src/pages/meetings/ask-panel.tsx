import {
  CHAT_QUESTION_MAX_CHARS,
  type ChatCite,
  type ChatMessage,
  type ChatScope,
  type ChatStreamEvent,
  type ChatThread,
  type ChatThreadDetail,
  type ChatWider,
} from "@openstyle/validations";
import { MissingModelBanner } from "@renderer/components/missing-model-banner";
import { Button } from "@renderer/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@renderer/components/ui/select";
import { Textarea } from "@renderer/components/ui/textarea";
import { queryKeys } from "@renderer/lib/query";
import { cn } from "@renderer/lib/utils";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Square } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import {
  AskRequestError,
  applyChatAction,
  attachStream,
  createThread,
  dismissChatAction,
  fetchScopeSize,
  fetchThread,
  fetchThreads,
  postQuestion,
  stopTurn,
  streamQuestion,
} from "./ask-api";
import {
  type ActionCardHandlers,
  AskAnswer,
  type CiteActions,
  type ClarifyActions,
  StreamingAnswer,
} from "./ask-blocks";
import {
  ASK_WARMING_AFTER_MS,
  type AskErrorView,
  askErrorView,
  checkQuestion,
  clarifyAnywayTurn,
  danglingQuestion,
  mergeMessages,
  progressKey,
  readSelectedThread,
  rememberSelectedThread,
  scopeKey,
  showAllTurn,
  threadTitle,
  unsavedQuestion,
  widenedScope,
  widerOffer,
} from "./ask-model";

const EXAMPLE_KEYS = ["exampleDecisions", "exampleActions", "exampleStatus"];

interface AskFailure {
  question: string | null;
  view: AskErrorView;
}

export interface AskPanelStrings {
  title: string;
  empty: string;
  placeholder: string;
  threads: string;
}

export interface AskPanelProps {
  scope: ChatScope;
  scopeText: string;
  strings: AskPanelStrings;
  actions: CiteActions;
  threads: "select" | "list";
  initialThreadId?: string | null;
  folderName?: (id: string) => string | null;
}

interface LiveStreamState {
  threadId: string;
  text: string;
  cites: ChatCite[];
  stage: "reading" | "searching" | "thinking" | "tool";
  detail: string | null;
}

export function AskPanel({
  scope,
  scopeText,
  strings,
  actions: baseActions,
  threads: threadsMode,
  initialThreadId = null,
  folderName,
}: AskPanelProps): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const listRef = useRef<HTMLDivElement>(null);
  const attachedThreadRef = useRef<string | null>(null);
  const key = scopeKey(scope);
  const actions: CiteActions = {
    ...baseActions,
    showTitle: scope.kind !== "meeting",
  };

  const [selected, setSelectedState] = useState<string | null>(
    () => initialThreadId ?? readSelectedThread(key),
  );
  const setSelected = (v: string | null): void => {
    rememberSelectedThread(key, v);
    setSelectedState(v);
  };
  const [input, setInput] = useState("");
  const [pending, setPending] = useState<string | null>(null);
  const [widening, setWidening] = useState(false);
  const [stream, setStream] = useState<LiveStreamState | null>(null);
  const [failure, setFailure] = useState<AskFailure | null>(null);
  const [slow, setSlow] = useState(false);

  const { data: scopeSize } = useQuery({
    queryKey: queryKeys.chat.scopeSize(key),
    queryFn: () => fetchScopeSize(scope),
    staleTime: 30_000,
  });
  const { data: threads = [] } = useQuery({
    queryKey: queryKeys.chat.threads(key),
    queryFn: () => fetchThreads(scope),
    staleTime: 0,
  });
  const activeId =
    selected === "new" ? null : (selected ?? threads[0]?.id ?? null);
  const activeThread = threads.find((th) => th.id === activeId) ?? null;

  const { data: detail } = useQuery({
    queryKey: queryKeys.chat.thread(activeId ?? ""),
    queryFn: () => fetchThread(activeId ?? ""),
    enabled: activeId !== null,
    refetchInterval: (query) =>
      query.state.data?.pending && stream?.threadId !== activeId ? 1500 : false,
  });
  const messages: ChatMessage[] = activeId ? (detail?.messages ?? []) : [];
  const serverPending = activeId !== null && detail?.pending === true;

  const mergeThreadMessages = useCallback(
    (threadId: string, add: ChatMessage[], stillPending: boolean): void => {
      queryClient.setQueryData<ChatThreadDetail | undefined>(
        queryKeys.chat.thread(threadId),
        (prev) =>
          prev && {
            ...prev,
            messages: mergeMessages(prev.messages, add),
            pending: stillPending,
            failure: null,
          },
      );
    },
    [queryClient],
  );

  const handleStreamEvent = useCallback(
    (threadId: string, questionFallback: string | null) =>
      (ev: ChatStreamEvent): void => {
        switch (ev.type) {
          case "user":
            mergeThreadMessages(threadId, [ev.message], true);
            break;
          case "status":
            setStream((prev) => ({
              threadId,
              text: prev?.threadId === threadId ? prev.text : "",
              cites: prev?.threadId === threadId ? prev.cites : [],
              stage: ev.stage,
              detail: ev.detail ?? null,
            }));
            break;
          case "sources":
            setStream((prev) => ({
              threadId,
              text: prev?.threadId === threadId ? prev.text : "",
              cites: ev.cites,
              stage: prev?.threadId === threadId ? prev.stage : "thinking",
              detail: prev?.threadId === threadId ? prev.detail : null,
            }));
            break;
          case "delta":
            setStream((prev) => ({
              threadId,
              text: (prev?.threadId === threadId ? prev.text : "") + ev.text,
              cites: prev?.threadId === threadId ? prev.cites : [],
              stage: "thinking",
              detail: null,
            }));
            break;
          case "done":
            mergeThreadMessages(threadId, [ev.assistant], false);
            setStream((prev) => (prev?.threadId === threadId ? null : prev));
            void queryClient.invalidateQueries({
              queryKey: queryKeys.chat.threads(key),
            });
            if (
              ev.assistant.blocks.some(
                (b) => b.kind === "action_proposal" && b.auto_applied,
              )
            ) {
              void queryClient.invalidateQueries({
                queryKey: queryKeys.meetings.all,
              });
            }
            break;
          case "error":
            setStream((prev) => (prev?.threadId === threadId ? null : prev));
            if (ev.reason !== "stopped") {
              setFailure({
                question: questionFallback,
                view: askErrorView(null, ev.reason),
              });
            }
            void queryClient.invalidateQueries({
              queryKey: queryKeys.chat.thread(threadId),
            });
            break;
        }
      },
    [key, mergeThreadMessages, queryClient],
  );

  // Reattach to an in-flight turn when opening or returning to a thread.
  useEffect(() => {
    if (!activeId || !serverPending || pending !== null) return;
    if (attachedThreadRef.current === activeId) return;
    attachedThreadRef.current = activeId;
    const controller = new AbortController();
    void attachStream(
      activeId,
      handleStreamEvent(activeId, null),
      controller.signal,
    )
      .catch(() => {})
      .finally(() => {
        if (attachedThreadRef.current === activeId) {
          attachedThreadRef.current = null;
        }
      });
    return () => {
      controller.abort();
      if (attachedThreadRef.current === activeId) {
        attachedThreadRef.current = null;
      }
    };
  }, [activeId, serverPending, pending, handleStreamEvent]);

  const working = pending !== null || widening || stream?.threadId === activeId;

  useEffect(() => {
    setSlow(false);
    if (!working) return;
    const timer = setTimeout(() => setSlow(true), ASK_WARMING_AFTER_MS);
    return () => clearTimeout(timer);
  }, [working]);

  // Smart auto-scroll: stay pinned to the bottom while streaming unless the user scrolled up.
  const activeStreamText = stream?.threadId === activeId ? stream.text : "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: scroll on stream growth and new messages
  useEffect(() => {
    const list = listRef.current;
    if (!list) return;
    const nearBottom =
      list.scrollHeight - list.scrollTop - list.clientHeight < 96;
    if (nearBottom || messages.length <= 2) {
      list.scrollTop = list.scrollHeight;
    }
  }, [messages.length, pending, activeStreamText, failure]);

  const failureView = (err: unknown): AskErrorView =>
    askErrorView(
      err instanceof AskRequestError ? err.status : null,
      err instanceof AskRequestError ? err.reason : null,
    );

  const send = async (
    raw: string,
    mode: "pick" | "anyway" | "all" = "pick",
  ): Promise<void> => {
    const check = checkQuestion(raw);
    if (!check.ok || working || serverPending) return;
    setFailure(null);
    setPending(check.text);
    setInput("");
    let threadId = activeId;
    try {
      if (threadId === null) {
        const thread = await createThread(scope);
        threadId = thread.id;
        queryClient.setQueryData<ChatThreadDetail>(
          queryKeys.chat.thread(thread.id),
          { thread, messages: [], pending: true, failure: null },
        );
        setSelected(thread.id);
      }
      if (mode === "anyway" || mode === "all") {
        const reply = await postQuestion(
          threadId,
          mode === "anyway"
            ? clarifyAnywayTurn(check.text)
            : showAllTurn(check.text),
        );
        mergeThreadMessages(threadId, [reply.user, reply.assistant], false);
      } else {
        attachedThreadRef.current = threadId;
        setStream({
          threadId,
          text: "",
          cites: [],
          stage: "reading",
          detail: null,
        });
        await streamQuestion(
          threadId,
          check.text,
          handleStreamEvent(threadId, check.text),
        );
      }
      await queryClient.invalidateQueries({
        queryKey: queryKeys.chat.threads(key),
      });
    } catch (err) {
      setStream((prev) => (prev?.threadId === threadId ? null : prev));
      setFailure({ question: check.text, view: failureView(err) });
    } finally {
      if (threadId && attachedThreadRef.current === threadId) {
        attachedThreadRef.current = null;
      }
      setPending(null);
    }
  };

  const widen = async (): Promise<void> => {
    if (activeId === null || working || serverPending) return;
    setFailure(null);
    setWidening(true);
    try {
      const reply = await postQuestion(activeId, { widen: true });
      mergeThreadMessages(activeId, [reply.user, reply.assistant], false);
      await queryClient.invalidateQueries({
        queryKey: queryKeys.chat.threads(key),
      });
    } catch (err) {
      setFailure({ question: null, view: failureView(err) });
    } finally {
      setWidening(false);
    }
  };

  const check = checkQuestion(input);
  const busy = working || serverPending;
  const activeStage =
    stream?.threadId === activeId
      ? { stage: stream.stage, count: null, detail: stream.detail }
      : detail?.progress;
  const step = progressKey(activeStage);
  const statusText = step
    ? t(step.key, { count: step.count, ...step.vars })
    : slow
      ? t("meetings.ask.warming")
      : t("meetings.ask.thinking");
  const dangling =
    !working && !failure ? danglingQuestion(messages, serverPending) : null;
  const empty = messages.length === 0 && !busy && !failure;
  const lastAssistantId = messages.findLast((m) => m.role === "assistant")?.id;

  const threadLabel = (thread: ChatThread): string =>
    threadTitle(thread) ??
    t("meetings.ask.threadUntitled", {
      date: new Intl.DateTimeFormat(i18n.language, {
        dateStyle: "medium",
        timeStyle: "short",
      }).format(new Date(thread.created_at)),
    });

  const scopeNote = (message: ChatMessage): string | null => {
    const used = widenedScope(message, scope);
    if (!used) return null;
    if (used.kind === "all") return t("meetings.ask.searchedEverything");
    const name = used.kind === "folder" ? folderName?.(used.id) : null;
    return name
      ? t("meetings.ask.searchedFolder", { name })
      : t("meetings.ask.searchedWider");
  };

  const onWiden = (_wider: ChatWider): void => void widen();
  const lastQuestion = messages.findLast((m) => m.role === "user")?.content;
  const clarifyActions: ClarifyActions = {
    pick: (ask) => void send(ask),
    anyway: () => {
      if (lastQuestion) void send(lastQuestion, "anyway");
    },
    showAll: () => {
      if (lastQuestion) void send(lastQuestion, "all");
    },
  };

  const [busyActionId, setBusyActionId] = useState<string | null>(null);
  const actionHandlers: ActionCardHandlers | undefined = activeId
    ? {
        busyActionId,
        apply: (actionId, opts) => {
          const targetThreadId = activeId;
          setBusyActionId(actionId);
          void applyChatAction(targetThreadId, actionId, opts)
            .then((res) => {
              mergeThreadMessages(targetThreadId, [res.message], false);
              if (res.ok) {
                void queryClient.invalidateQueries({
                  queryKey: queryKeys.meetings.all,
                });
              }
              if (opts?.alwaysAllowFolder) {
                void queryClient.invalidateQueries({
                  queryKey: queryKeys.settings,
                });
              }
            })
            .catch(() => {})
            .finally(() => {
              setBusyActionId((prev) => (prev === actionId ? null : prev));
            });
        },
        dismiss: (actionId) => {
          const targetThreadId = activeId;
          setBusyActionId(actionId);
          void dismissChatAction(targetThreadId, actionId)
            .then((updated) => {
              mergeThreadMessages(targetThreadId, [updated], false);
            })
            .catch(() => {})
            .finally(() => {
              setBusyActionId((prev) => (prev === actionId ? null : prev));
            });
        },
      }
    : undefined;

  const liveStream =
    stream?.threadId === activeId
      ? stream
      : serverPending &&
          (detail?.streaming_text || (detail?.streaming_cites?.length ?? 0) > 0)
        ? {
            threadId: activeId ?? "",
            text: detail?.streaming_text ?? "",
            cites: detail?.streaming_cites ?? [],
            stage: "thinking" as const,
            detail: null,
          }
        : null;

  const newChat = (
    <Button
      variant="outline"
      size="sm"
      disabled={busy || (activeId === null && !failure)}
      onClick={() => {
        setFailure(null);
        setStream(null);
        setSelected("new");
      }}
      data-testid="meeting-ask-new"
    >
      <Plus data-icon="inline-start" />
      {t("meetings.ask.newChat")}
    </Button>
  );

  const conversation = (
    <div className="flex min-w-0 flex-1 flex-col gap-3">
      <MissingModelBanner tasks={["ask", "search"]} className="mb-0" />
      <div
        ref={listRef}
        className={cn(
          "flex min-h-24 flex-col gap-3 overflow-y-auto pr-1 text-[12.5px] leading-snug",
          threadsMode === "list"
            ? "max-h-[max(10rem,calc(100vh-27rem))]"
            : "max-h-[min(60vh,34rem)]",
        )}
        data-testid="meeting-ask-messages"
      >
        {empty && (
          <div className="flex flex-col items-start gap-2">
            <p className="text-muted-foreground m-0">{strings.empty}</p>
            <div className="flex flex-wrap gap-2">
              {EXAMPLE_KEYS.map((exampleKey) => (
                <Button
                  key={exampleKey}
                  variant="outline"
                  size="sm"
                  className="h-auto max-w-full py-1 whitespace-normal"
                  onClick={() => setInput(t(`meetings.ask.${exampleKey}`))}
                  data-testid="meeting-ask-example"
                >
                  {t(`meetings.ask.${exampleKey}`)}
                </Button>
              ))}
            </div>
          </div>
        )}
        {messages.map((m) => (
          <div key={m.id} data-testid={`meeting-ask-${m.role}`}>
            {m.role === "user" ? (
              <UserBubble text={m.content} />
            ) : (
              <AskAnswer
                message={m}
                actions={actions}
                scopeNote={scopeNote(m)}
                {...(actionHandlers ? { onAction: actionHandlers } : {})}
                {...(m.id === lastAssistantId && !busy && widerOffer(m)
                  ? { onWiden }
                  : {})}
                {...(m.id === lastAssistantId && !busy
                  ? { onClarify: clarifyActions }
                  : {})}
              />
            )}
          </div>
        ))}
        {pending !== null && unsavedQuestion(messages, pending) !== null && (
          <div data-testid="meeting-ask-user">
            <UserBubble text={pending} />
          </div>
        )}
        {liveStream && (
          <StreamingAnswer
            text={liveStream.text}
            cites={liveStream.cites}
            actions={actions}
            statusText={statusText}
          />
        )}
        {dangling !== null && (
          <AskError
            view={askErrorView(null, null)}
            onRetry={() => void send(dangling)}
            onModels={() => navigate("/settings/models")}
            onSettings={() => navigate("/settings#meetings")}
          />
        )}
        {failure && (
          <>
            {failure.question !== null &&
              unsavedQuestion(messages, failure.question) !== null && (
                <div data-testid="meeting-ask-user">
                  <UserBubble text={failure.question} />
                </div>
              )}
            <AskError
              view={failure.view}
              onRetry={() =>
                void (failure.question === null
                  ? widen()
                  : send(failure.question))
              }
              onModels={() => navigate("/settings/models")}
              onSettings={() => navigate("/settings#meetings")}
            />
          </>
        )}
      </div>

      <div
        role="status"
        aria-live="polite"
        className="text-muted-foreground min-h-4 text-[12px]"
        data-testid="meeting-ask-status"
      >
        {busy && !liveStream?.text && statusText}
      </div>

      <div className="flex shrink-0 flex-col gap-1">
        <div className="flex items-end gap-2">
          <Textarea
            value={input}
            maxLength={CHAT_QUESTION_MAX_CHARS}
            rows={2}
            disabled={busy}
            placeholder={strings.placeholder}
            aria-label={t("meetings.ask.inputLabel")}
            className="min-h-10 max-h-40 resize-none text-[13px]"
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => {
              if (
                e.key === "Enter" &&
                !e.shiftKey &&
                !e.nativeEvent.isComposing
              ) {
                e.preventDefault();
                void send(input);
              }
            }}
            data-testid="meeting-ask-input"
          />
          {busy ? (
            <Button
              variant="outline"
              size="sm"
              disabled={!activeId}
              onClick={() => activeId && void stopTurn(activeId)}
              data-testid="meeting-ask-stop"
            >
              <Square className="size-3 fill-current" aria-hidden="true" />
              {t("meetings.ask.stop")}
            </Button>
          ) : (
            <Button
              size="sm"
              disabled={!check.ok}
              onClick={() => void send(input)}
              data-testid="meeting-ask-send"
            >
              {t("meetings.ask.send")}
            </Button>
          )}
        </div>
        <span className="text-muted-foreground text-[11px]">
          {t("meetings.ask.hint", { max: CHAT_QUESTION_MAX_CHARS })}
        </span>
      </div>
    </div>
  );

  return (
    <section
      className="flex min-w-0 flex-col gap-3"
      data-testid="meeting-ask"
      data-scope={key}
      aria-label={strings.title}
    >
      <div className="flex min-w-0 items-center justify-between gap-2">
        <div className="flex min-w-0 flex-1 items-baseline gap-2 overflow-hidden">
          <span
            className="text-foreground shrink-0 text-[12.5px] font-medium"
            data-testid="meeting-ask-scope"
          >
            {scopeText}
          </span>
          {scopeSize !== undefined && (
            <span
              className="text-muted-foreground truncate text-[11.5px]"
              data-testid="meeting-ask-scope-size"
            >
              {t("meetings.ask.scopeSize", { count: scopeSize })}
            </span>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {threadsMode === "select" && threads.length > 0 && (
            <Select
              value={activeId ?? ""}
              onValueChange={(v) => {
                setFailure(null);
                setSelected(v);
              }}
              disabled={busy}
            >
              <SelectTrigger
                className="w-44 max-w-[11rem]"
                aria-label={strings.threads}
                data-testid="meeting-ask-threads"
              >
                <AskSelectValue
                  placeholder={t("meetings.ask.threadNew")}
                  label={activeThread ? threadLabel(activeThread) : null}
                />
              </SelectTrigger>
              <SelectContent>
                {threads.map((th) => (
                  <SelectItem key={th.id} value={th.id}>
                    {threadLabel(th)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
          {newChat}
        </div>
      </div>

      {threadsMode === "list" ? (
        <div className="flex min-w-0 flex-col gap-4 min-[820px]:flex-row">
          <nav
            aria-label={strings.threads}
            className="flex shrink-0 flex-col gap-1 min-[820px]:w-56"
            data-testid="ask-thread-list"
          >
            <span className="text-muted-foreground mono text-[9px] uppercase tracking-[0.14em]">
              {strings.threads}
            </span>
            {threads.length === 0 ? (
              <p className="text-muted-foreground m-0 text-[12px]">
                {t("meetings.ask.noThreads")}
              </p>
            ) : (
              <ul className="m-0 flex max-h-[max(10rem,calc(100vh-27rem))] list-none flex-col gap-1 overflow-y-auto p-0">
                {threads.map((th) => (
                  <li key={th.id}>
                    <button
                      type="button"
                      disabled={busy}
                      aria-current={th.id === activeId ? "true" : undefined}
                      onClick={() => {
                        setFailure(null);
                        setSelected(th.id);
                      }}
                      data-testid="ask-thread-item"
                      className={cn(
                        "w-full rounded-md px-2.5 py-1.5 text-left text-[12.5px] leading-snug break-words",
                        "hover:bg-muted focus-visible:ring-ring/50 focus-visible:ring-[3px] focus-visible:outline-none",
                        "disabled:cursor-not-allowed disabled:opacity-60",
                        th.id === activeId
                          ? "bg-muted text-foreground font-medium"
                          : "text-muted-foreground",
                      )}
                    >
                      {threadLabel(th)}
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </nav>
          {conversation}
        </div>
      ) : (
        conversation
      )}
    </section>
  );
}

export function AskSelectValue({
  placeholder,
  label,
}: {
  placeholder: string;
  label: string | null;
}): React.JSX.Element {
  return (
    <SelectValue placeholder={placeholder} className="min-w-0">
      {label === null ? null : <span className="truncate">{label}</span>}
    </SelectValue>
  );
}

function UserBubble({ text }: { text: string }): React.JSX.Element {
  const { t } = useTranslation();
  return (
    <div className="flex justify-end">
      <p
        className={cn(
          "bg-muted text-foreground m-0 max-w-[85%] rounded-lg px-3 py-1.5 break-words whitespace-pre-wrap",
        )}
      >
        <span className="sr-only">{t("meetings.ask.you")}: </span>
        {text}
      </p>
    </div>
  );
}

function AskError({
  view,
  onRetry,
  onModels,
  onSettings,
}: {
  view: AskErrorView;
  onRetry: () => void;
  onModels: () => void;
  onSettings: () => void;
}): React.JSX.Element {
  const { t } = useTranslation();
  return (
    <div
      className="border-destructive/40 bg-destructive/10 text-destructive flex flex-wrap items-center gap-2 rounded-lg border px-3 py-2"
      data-testid="meeting-ask-error"
      data-error={view.key}
    >
      <span className="min-w-0 flex-1">{t(`meetings.ask.${view.key}`)}</span>
      {view.action === "retry" && (
        <Button
          variant="outline"
          size="sm"
          onClick={onRetry}
          data-testid="meeting-ask-retry"
        >
          {t("meetings.ask.retry")}
        </Button>
      )}
      {view.action === "models" && (
        <Button
          variant="outline"
          size="sm"
          onClick={onModels}
          data-testid="meeting-ask-open-models"
        >
          {t("meetings.ask.openModels")}
        </Button>
      )}
      {view.action === "settings" && (
        <Button
          variant="outline"
          size="sm"
          onClick={onSettings}
          data-testid="meeting-ask-open-settings"
        >
          {t("meetings.ask.openSettings")}
        </Button>
      )}
    </div>
  );
}
