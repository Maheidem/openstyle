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
import {
  Conversation,
  ConversationContent,
  ConversationScrollButton,
} from "@renderer/components/ai-elements/conversation";
import {
  Message,
  MessageAction,
  MessageContent,
} from "@renderer/components/ai-elements/message";
import { MissingModelBanner } from "@renderer/components/missing-model-banner";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@renderer/components/ui/alert-dialog";
import { Button } from "@renderer/components/ui/button";
import { Input } from "@renderer/components/ui/input";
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
import {
  ArrowUp,
  Check,
  Copy,
  Pencil,
  Plus,
  Search,
  Square,
  Trash2,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import {
  AskRequestError,
  applyChatAction,
  attachStream,
  createThread,
  deleteThread,
  dismissChatAction,
  fetchScopeSize,
  fetchThread,
  fetchThreads,
  postQuestion,
  renameThread,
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
  filterThreads,
  lastUserPrompt,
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
  initialDraft?: string | null;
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
  initialDraft = null,
  folderName,
}: AskPanelProps): React.JSX.Element {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const attachedThreadRef = useRef<string | null>(null);
  const [threadSearch, setThreadSearch] = useState("");
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [renameSaving, setRenameSaving] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<ChatThread | null>(null);
  const [deleting, setDeleting] = useState(false);
  const key = scopeKey(scope);
  const actions: CiteActions = {
    ...baseActions,
    showTitle: scope.kind !== "meeting",
  };

  const [selected, setSelectedState] = useState<string | null>(
    () => initialThreadId ?? (initialDraft ? "new" : readSelectedThread(key)),
  );
  const setSelected = (v: string | null): void => {
    rememberSelectedThread(key, v);
    setSelectedState(v);
  };
  const [input, setInput] = useState(() => initialDraft ?? "");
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

  const beginRename = (th: ChatThread): void => {
    setRenamingId(th.id);
    setRenameDraft(th.title?.trim() ?? "");
  };

  const commitRename = async (): Promise<void> => {
    if (!renamingId || renameSaving) return;
    const targetId = renamingId;
    const trimmed = renameDraft.trim();
    const existing = threads.find((th) => th.id === targetId);
    setRenamingId(null);
    if (!trimmed || trimmed === (existing?.title?.trim() ?? "")) return;
    setRenameSaving(true);
    try {
      const updated = await renameThread(targetId, trimmed);
      queryClient.setQueryData<ChatThread[]>(
        queryKeys.chat.threads(key),
        (prev) =>
          prev?.map((th) => (th.id === updated.id ? updated : th)) ?? prev,
      );
      queryClient.setQueryData<ChatThreadDetail>(
        queryKeys.chat.thread(targetId),
        (prev) => (prev ? { ...prev, thread: updated } : prev),
      );
    } catch {
      // Keep previous title on failure.
    } finally {
      setRenameSaving(false);
    }
  };

  const confirmDelete = async (): Promise<void> => {
    if (!deleteTarget || deleting) return;
    const target = deleteTarget;
    setDeleting(true);
    try {
      await deleteThread(target.id);
      const remaining = threads.filter((th) => th.id !== target.id);
      queryClient.setQueryData<ChatThread[]>(
        queryKeys.chat.threads(key),
        remaining,
      );
      queryClient.removeQueries({
        queryKey: queryKeys.chat.thread(target.id),
      });
      if (activeId === target.id) {
        setFailure(null);
        setStream(null);
        setSelected(remaining[0]?.id ?? "new");
      }
      setDeleteTarget(null);
    } catch (err) {
      setFailure({ question: null, view: failureView(err) });
      setDeleteTarget(null);
    } finally {
      setDeleting(false);
    }
  };

  const visibleThreads = filterThreads(threads, threadSearch);
  const lastPrompt = lastUserPrompt(messages);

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
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3">
      <div className="mx-auto w-full max-w-3xl px-4">
        <MissingModelBanner tasks={["ask", "search"]} className="mb-0" />
      </div>
      <Conversation
        className={cn(
          "text-[13px] leading-snug",
          threadsMode === "list"
            ? "min-h-0 flex-1"
            : "h-[min(62vh,38rem)] min-h-40 flex-none",
        )}
        data-testid="meeting-ask-messages"
      >
        <ConversationContent>
          {empty && (
            <div className="flex flex-col items-start gap-2.5 py-2">
              <p className="text-muted-foreground m-0 text-[13px]">
                {strings.empty}
              </p>
              <div className="flex flex-wrap gap-2">
                {EXAMPLE_KEYS.map((exampleKey) => (
                  <Button
                    key={exampleKey}
                    variant="outline"
                    size="sm"
                    className="h-auto max-w-full rounded-full px-3 py-1.5 text-[12px] whitespace-normal"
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
                  {...(m.id === lastAssistantId && !busy && lastPrompt
                    ? { onRegenerate: () => void send(lastPrompt) }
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
        </ConversationContent>
        <ConversationScrollButton label={t("meetings.ask.scrollToBottom")} />
      </Conversation>

      <div className="mx-auto flex w-full max-w-3xl shrink-0 flex-col gap-2 px-4">
        <div
          role="status"
          aria-live="polite"
          className="text-muted-foreground min-h-4 text-[12px]"
          data-testid="meeting-ask-status"
        >
          {busy && !liveStream?.text && statusText}
        </div>

        <div className="border-input bg-card focus-within:ring-ring/40 flex shrink-0 flex-col gap-1.5 rounded-xl border p-2 shadow-xs transition-shadow focus-within:ring-2">
          <Textarea
            value={input}
            maxLength={CHAT_QUESTION_MAX_CHARS}
            rows={2}
            disabled={busy}
            placeholder={strings.placeholder}
            aria-label={t("meetings.ask.inputLabel")}
            className="max-h-40 min-h-10 resize-none border-0 bg-transparent px-1.5 py-1 text-[13px] shadow-none focus-visible:ring-0"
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
          <div className="flex items-center justify-between gap-2 px-1">
            <span className="text-muted-foreground text-[11px]">
              {t("meetings.ask.hint", { max: CHAT_QUESTION_MAX_CHARS })}
            </span>
            <div className="flex items-center gap-2">
              {input.length > CHAT_QUESTION_MAX_CHARS * 0.8 && (
                <span className="text-muted-foreground mono text-[10.5px]">
                  {input.length}/{CHAT_QUESTION_MAX_CHARS}
                </span>
              )}
              {busy ? (
                <Button
                  variant="outline"
                  size="sm"
                  className="h-7 gap-1.5 rounded-lg px-2.5 text-[12px]"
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
                  className="h-7 gap-1 rounded-lg px-2.5 text-[12px]"
                  disabled={!check.ok}
                  onClick={() => void send(input)}
                  data-testid="meeting-ask-send"
                >
                  <ArrowUp className="size-3.5" aria-hidden="true" />
                  {t("meetings.ask.send")}
                </Button>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );

  return (
    <section
      className={cn(
        "flex min-w-0 flex-col gap-3",
        threadsMode === "list" && "min-h-0 flex-1",
      )}
      data-testid="meeting-ask"
      data-scope={key}
      aria-label={strings.title}
    >
      <div className="flex min-w-0 shrink-0 items-center justify-between gap-2">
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
            <>
              {activeThread && renamingId === activeThread.id ? (
                <div className="flex items-center gap-1">
                  <Input
                    value={renameDraft}
                    autoFocus
                    maxLength={200}
                    aria-label={t("meetings.ask.renamePlaceholder")}
                    placeholder={t("meetings.ask.renamePlaceholder")}
                    className="h-8 w-44 text-[12.5px]"
                    data-testid="ask-thread-rename-input"
                    onChange={(e) => setRenameDraft(e.target.value)}
                    onBlur={() => void commitRename()}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        void commitRename();
                      } else if (e.key === "Escape") {
                        e.preventDefault();
                        setRenamingId(null);
                      }
                    }}
                  />
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    aria-label={t("meetings.ask.cancel")}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => setRenamingId(null)}
                  >
                    <X className="size-3.5" aria-hidden="true" />
                  </Button>
                </div>
              ) : (
                <>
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
                  {activeThread && (
                    <>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-xs"
                        disabled={busy}
                        aria-label={t("meetings.ask.rename")}
                        title={t("meetings.ask.rename")}
                        data-testid="ask-thread-rename"
                        onClick={() => beginRename(activeThread)}
                      >
                        <Pencil className="size-3.5" aria-hidden="true" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-xs"
                        disabled={busy}
                        aria-label={t("meetings.ask.delete")}
                        title={t("meetings.ask.delete")}
                        data-testid="ask-thread-delete"
                        className="text-muted-foreground hover:text-destructive"
                        onClick={() => setDeleteTarget(activeThread)}
                      >
                        <Trash2 className="size-3.5" aria-hidden="true" />
                      </Button>
                    </>
                  )}
                </>
              )}
            </>
          )}
          {newChat}
        </div>
      </div>

      {threadsMode === "list" ? (
        <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-4 min-[820px]:flex-row">
          <nav
            aria-label={strings.threads}
            className="flex min-h-0 shrink-0 flex-col gap-2 min-[820px]:w-60 min-[820px]:border-r min-[820px]:border-border/60 min-[820px]:pr-4"
            data-testid="ask-thread-list"
          >
            <span className="text-muted-foreground mono text-[9px] uppercase tracking-[0.14em]">
              {strings.threads}
            </span>
            {threads.length > 3 && (
              <div className="relative">
                <Search
                  className="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2"
                  aria-hidden="true"
                />
                <Input
                  value={threadSearch}
                  onChange={(e) => setThreadSearch(e.target.value)}
                  placeholder={t("meetings.ask.searchThreads")}
                  aria-label={t("meetings.ask.searchThreads")}
                  className="h-7 pl-7 text-[12px]"
                  data-testid="ask-thread-search"
                />
              </div>
            )}
            {visibleThreads.length === 0 ? (
              <p className="text-muted-foreground m-0 text-[12px]">
                {t("meetings.ask.noThreads")}
              </p>
            ) : (
              <ul className="m-0 flex min-h-0 flex-1 list-none flex-col gap-1 overflow-y-auto p-0 pr-1">
                {visibleThreads.map((th) => {
                  const isActive = th.id === activeId;
                  const isRenaming = renamingId === th.id;
                  return (
                    <li
                      key={th.id}
                      className="group/thread relative flex items-center"
                    >
                      {isRenaming ? (
                        <Input
                          value={renameDraft}
                          autoFocus
                          maxLength={200}
                          aria-label={t("meetings.ask.renamePlaceholder")}
                          placeholder={t("meetings.ask.renamePlaceholder")}
                          className="h-8 w-full text-[12.5px]"
                          data-testid="ask-thread-rename-input"
                          onChange={(e) => setRenameDraft(e.target.value)}
                          onBlur={() => void commitRename()}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") {
                              e.preventDefault();
                              void commitRename();
                            } else if (e.key === "Escape") {
                              e.preventDefault();
                              setRenamingId(null);
                            }
                          }}
                        />
                      ) : (
                        <>
                          <button
                            type="button"
                            disabled={busy}
                            aria-current={isActive ? "true" : undefined}
                            onClick={() => {
                              setFailure(null);
                              setSelected(th.id);
                            }}
                            onDoubleClick={() => {
                              if (!busy) beginRename(th);
                            }}
                            data-testid="ask-thread-item"
                            className={cn(
                              "w-full rounded-[10px] border py-2 pr-12 pl-3 text-left text-[13px] leading-snug break-words transition-colors",
                              "focus-visible:ring-ring/50 focus-visible:ring-[3px] focus-visible:outline-none",
                              "disabled:cursor-not-allowed disabled:opacity-60",
                              isActive
                                ? "border-[var(--accent-passive-border)] bg-[var(--accent-passive-tint)] text-[color:var(--accent-passive-ink)] font-medium"
                                : "border-transparent text-muted-foreground hover:border-border/80 hover:bg-card hover:text-foreground",
                            )}
                          >
                            <span className="line-clamp-2">
                              {threadLabel(th)}
                            </span>
                          </button>
                          <div
                            className={cn(
                              "absolute right-1 flex items-center gap-0.5 transition-opacity",
                              isActive
                                ? "opacity-80 hover:opacity-100"
                                : "opacity-0 group-focus-within/thread:opacity-100 group-hover/thread:opacity-100",
                            )}
                          >
                            <button
                              type="button"
                              disabled={busy}
                              aria-label={t("meetings.ask.rename")}
                              title={t("meetings.ask.rename")}
                              data-testid="ask-thread-rename"
                              onClick={(e) => {
                                e.stopPropagation();
                                beginRename(th);
                              }}
                              className="text-muted-foreground hover:bg-background hover:text-foreground rounded-full p-1 transition-colors disabled:opacity-40"
                            >
                              <Pencil className="size-3" aria-hidden="true" />
                            </button>
                            <button
                              type="button"
                              disabled={busy}
                              aria-label={t("meetings.ask.delete")}
                              title={t("meetings.ask.delete")}
                              data-testid="ask-thread-delete"
                              onClick={(e) => {
                                e.stopPropagation();
                                setDeleteTarget(th);
                              }}
                              className="text-muted-foreground hover:bg-background hover:text-destructive rounded-full p-1 transition-colors disabled:opacity-40"
                            >
                              <Trash2 className="size-3" aria-hidden="true" />
                            </button>
                          </div>
                        </>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}
          </nav>
          {conversation}
        </div>
      ) : (
        conversation
      )}

      <AlertDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open && !deleting) setDeleteTarget(null);
        }}
      >
        <AlertDialogContent size="sm">
          <AlertDialogHeader>
            <AlertDialogTitle>{t("meetings.ask.deleteTitle")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("meetings.ask.deleteBody", {
                title: deleteTarget ? threadLabel(deleteTarget) : "",
              })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={deleting}>
              {t("meetings.ask.cancel")}
            </AlertDialogCancel>
            <AlertDialogAction
              disabled={deleting}
              variant="destructive"
              data-testid="ask-thread-delete-confirm"
              onClick={() => void confirmDelete()}
            >
              {t("meetings.ask.deleteConfirm")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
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
  const [copied, setCopied] = useState(false);
  const copy = (): void => {
    void navigator.clipboard?.writeText(text).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };
  return (
    <Message from="user">
      <div className="flex w-full items-end justify-end gap-1.5">
        <MessageAction
          onClick={copy}
          aria-label={t("meetings.ask.copy")}
          title={copied ? t("meetings.ask.copied") : t("meetings.ask.copy")}
          data-testid="meeting-ask-user-copy"
          className="opacity-0 transition-opacity group-focus-within/msg:opacity-100 group-hover/msg:opacity-100"
        >
          {copied ? (
            <Check className="size-3" aria-hidden="true" />
          ) : (
            <Copy className="size-3" aria-hidden="true" />
          )}
        </MessageAction>
        <MessageContent from="user" className="whitespace-pre-wrap">
          <span className="sr-only">{t("meetings.ask.you")}: </span>
          {text}
        </MessageContent>
      </div>
    </Message>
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
