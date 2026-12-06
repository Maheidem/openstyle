import type {
  ChatActionProposalBlock,
  ChatBlock,
  ChatCite,
  ChatListItem,
  ChatMessage,
  ChatWider,
} from "@openstyle/validations";
import { Button } from "@renderer/components/ui/button";
import { datedTitle } from "@renderer/lib/format";
import { cn } from "@renderer/lib/utils";
import {
  Check,
  CheckSquare,
  Circle,
  Copy,
  FolderInput,
  Pencil,
  Tag,
  UserRoundPen,
} from "lucide-react";
import { Children, Fragment, type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  answerBlocks,
  type CiteTarget,
  citesForLabels,
  citeView,
  notFoundLeads,
  researchTrail,
  stripCiteMarkersForCopy,
  summarizeTrace,
} from "./ask-model";

/** How a chip finds its target and opens it. The Ask tab gives both. */
export interface CiteActions {
  resolve: (cite: ChatCite) => CiteTarget;
  open: (target: CiteTarget) => void;
  /** Folder and Everything scope: the chip shows the meeting title too (D20 design gap G1). */
  showTitle?: boolean;
}

/**
 * What a clarify chip does (D20). The last answer gets it while no turn runs.
 * Without it the block is answered: the chips are muted and disabled.
 */
export interface ClarifyActions {
  /** A chip sends its `ask` as the next question of the same thread. */
  pick: (ask: string) => void;
  /** "Answer anyway" sends the first question again with `no_clarify`. */
  anyway: () => void;
  /** "Show all" sends the question of a capped list again with `show_all` (11.9.16). */
  showAll?: () => void;
}

export interface ActionCardHandlers {
  apply: (actionId: string, opts?: { alwaysAllowFolder?: boolean }) => void;
  dismiss: (actionId: string) => void;
  busyActionId?: string | null;
}

/** A cite chip: a real button. Its name has the title and the time. */
function CiteChip({
  cite,
  actions,
}: {
  cite: ChatCite;
  actions: CiteActions;
}): React.JSX.Element {
  const { t } = useTranslation();
  const view = citeView(cite);
  const target = actions.resolve(cite);
  const removed = target.kind === "removed";
  // No date shows next to a chip: the title gets a `YY-MM-DD ` prefix. The
  // chip keeps its width, so the prefix cuts the title; the tooltip has all.
  const title = datedTitle(
    view.title ?? t("meetings.ask.untitled"),
    cite.started_at,
  );
  const name = removed
    ? t("meetings.ask.citeRemovedName", { label: view.label })
    : view.time
      ? t("meetings.ask.citeOpen", { title, time: view.time })
      : t("meetings.ask.citeOpenNoTime", { title });
  const visible = removed
    ? t("meetings.ask.citeRemoved")
    : (view.time ?? t("meetings.ask.citeSummary"));
  return (
    <button
      type="button"
      disabled={removed}
      aria-label={name}
      title={name}
      onClick={() => actions.open(target)}
      data-testid="meeting-ask-cite"
      className={cn(
        "border-border bg-muted text-muted-foreground mono rounded-md border px-1.5 py-0.5 text-[10px]",
        "hover:text-foreground focus-visible:ring-ring/50 focus-visible:ring-[3px] focus-visible:outline-none",
        "disabled:cursor-not-allowed disabled:opacity-60",
      )}
    >
      <span>{view.label}</span>
      {actions.showTitle && !removed && (
        <>
          {" · "}
          <span className="inline-block max-w-[11rem] truncate align-bottom">
            {title}
          </span>
        </>
      )}
      {" · "}
      {visible}
    </button>
  );
}

function CiteRow({
  cites,
  actions,
}: {
  cites: ChatCite[];
  actions: CiteActions;
}): React.JSX.Element | null {
  if (cites.length === 0) return null;
  return (
    <div className="mt-1 flex flex-wrap gap-1">
      {cites.map((c) => (
        <CiteChip key={c.label} cite={c} actions={actions} />
      ))}
    </div>
  );
}

/** One list item. The done state is a word and an icon, never colour alone. */
function ListItemRow({
  item,
  showDone,
  cites,
  actions,
}: {
  item: ChatListItem;
  showDone: boolean;
  cites: ChatCite[];
  actions: CiteActions;
}): React.JSX.Element {
  const { t } = useTranslation();
  const itemCites = item.label ? citesForLabels([item.label], cites) : [];
  return (
    <li className="flex flex-col gap-0.5" data-testid="meeting-ask-list-item">
      <div className="flex items-start gap-2">
        {showDone &&
          (item.done ? (
            <Check
              className="text-foreground mt-0.5 size-3.5 shrink-0"
              aria-hidden="true"
            />
          ) : (
            <Circle
              className="text-muted-foreground mt-0.5 size-3.5 shrink-0"
              aria-hidden="true"
            />
          ))}
        <span className="min-w-0 break-words">{item.text}</span>
      </div>
      <div className="text-muted-foreground flex flex-wrap gap-x-3 text-[11.5px]">
        {showDone && (
          <span>
            {item.done ? t("meetings.ask.done") : t("meetings.ask.open")}
          </span>
        )}
        {item.owner && (
          <span>{t("meetings.ask.owner", { name: item.owner })}</span>
        )}
        {item.due && <span>{t("meetings.ask.due", { date: item.due })}</span>}
      </div>
      <CiteRow cites={itemCites} actions={actions} />
    </li>
  );
}

const INLINE_CITE_SPLIT_RE = /(\[S\d+\])/gi;

function InlineCiteChip({
  cite,
  actions,
}: {
  cite: ChatCite;
  actions: CiteActions;
}): React.JSX.Element {
  const { t } = useTranslation();
  const view = citeView(cite);
  const target = actions.resolve(cite);
  const removed = target.kind === "removed";
  const title = datedTitle(
    view.title ?? t("meetings.ask.untitled"),
    cite.started_at,
  );
  const ariaLabel = removed
    ? t("meetings.ask.citeRemovedName", { label: view.label })
    : view.time
      ? t("meetings.ask.citeOpen", { title, time: view.time })
      : t("meetings.ask.citeOpenNoTime", { title });
  const shortTime = removed
    ? t("meetings.ask.citeRemoved")
    : (view.time ?? t("meetings.ask.citeSummary"));
  const tooltip = cite.text ? `${ariaLabel} — ${cite.text}` : ariaLabel;
  return (
    <button
      type="button"
      disabled={removed}
      aria-label={ariaLabel}
      title={tooltip}
      onClick={() => actions.open(target)}
      data-testid="meeting-ask-inline-cite"
      className={cn(
        "border-border bg-muted/80 text-muted-foreground mono mx-0.5 inline-flex items-center gap-1 rounded border px-1 py-0 align-baseline text-[10px] leading-tight",
        "hover:text-foreground hover:border-foreground/30 focus-visible:ring-ring/50 focus-visible:ring-[2px] focus-visible:outline-none",
        "disabled:cursor-not-allowed disabled:opacity-60",
      )}
    >
      {actions.showTitle && !removed && (
        <span className="max-w-[8rem] truncate">
          {view.title ?? t("meetings.ask.untitled")}
        </span>
      )}
      <span>{shortTime}</span>
    </button>
  );
}

function renderInlineCites(
  node: ReactNode,
  byLabel: ReadonlyMap<string, ChatCite>,
  actions: CiteActions,
): ReactNode {
  return Children.map(node, (child, idx) => {
    if (typeof child !== "string") return child;
    const parts = child.split(INLINE_CITE_SPLIT_RE);
    if (parts.length === 1) return child;
    return parts.map((part, i) => {
      const m = /^\[(S\d+)\]$/i.exec(part);
      if (!m) return part;
      const cite = byLabel.get(m[1].toUpperCase());
      if (!cite) return null;
      return (
        <InlineCiteChip
          key={`${idx}-${i}-${cite.label}`}
          cite={cite}
          actions={actions}
        />
      );
    });
  });
}

/** Conversational Markdown renderer with inline clickable `[S#]` citation chips. */
export function AskMarkdown({
  source,
  cites,
  actions,
  streaming = false,
}: {
  source: string;
  cites: readonly ChatCite[];
  actions: CiteActions;
  streaming?: boolean;
}): React.JSX.Element {
  const byLabel = new Map(cites.map((c) => [c.label.toUpperCase(), c]));
  const withCites = (children: ReactNode) =>
    renderInlineCites(children, byLabel, actions);

  return (
    <div
      className="text-foreground text-[13px] leading-[1.6] break-words"
      data-testid="meeting-ask-block-markdown"
    >
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          h1: ({ children }) => (
            <h1 className="text-foreground mt-3 mb-1.5 text-[15px] font-semibold first:mt-0">
              {withCites(children)}
            </h1>
          ),
          h2: ({ children }) => (
            <h2 className="text-foreground mt-3 mb-1.5 text-[14px] font-semibold first:mt-0">
              {withCites(children)}
            </h2>
          ),
          h3: ({ children }) => (
            <h3 className="text-foreground mt-2.5 mb-1 text-[13px] font-semibold first:mt-0">
              {withCites(children)}
            </h3>
          ),
          p: ({ children }) => (
            <p className="my-1.5 first:mt-0 last:mb-0">{withCites(children)}</p>
          ),
          ul: ({ children }) => (
            <ul className="my-1.5 list-disc space-y-1 pl-5 first:mt-0 last:mb-0">
              {children}
            </ul>
          ),
          ol: ({ children }) => (
            <ol className="my-1.5 list-decimal space-y-1 pl-5 first:mt-0 last:mb-0">
              {children}
            </ol>
          ),
          li: ({ children }) => (
            <li className="leading-[1.55]">{withCites(children)}</li>
          ),
          strong: ({ children }) => (
            <strong className="font-semibold">{withCites(children)}</strong>
          ),
          em: ({ children }) => <em>{withCites(children)}</em>,
          blockquote: ({ children }) => (
            <blockquote className="border-border text-muted-foreground my-2 border-l-2 pl-3">
              {children}
            </blockquote>
          ),
          a: ({ href, children }) => (
            <a
              href={href}
              target="_blank"
              rel="noreferrer"
              className="text-primary underline underline-offset-2"
            >
              {children}
            </a>
          ),
          code: ({ className, children }) => {
            const block = className?.includes("language-");
            return block ? (
              <code className="mono text-[12px]">{children}</code>
            ) : (
              <code className="bg-muted mono rounded px-1 py-0.5 text-[12px]">
                {children}
              </code>
            );
          },
          pre: ({ children }) => (
            <pre className="border-border bg-muted/50 my-2 overflow-auto rounded-lg border p-2.5">
              {children}
            </pre>
          ),
          hr: () => <hr className="border-border my-3" />,
          table: ({ children }) => (
            <div className="border-border my-2 overflow-x-auto rounded-lg border">
              <table className="w-full border-collapse text-left text-[12px]">
                {children}
              </table>
            </div>
          ),
          thead: ({ children }) => (
            <thead className="bg-muted/60 text-muted-foreground">
              {children}
            </thead>
          ),
          tbody: ({ children }) => (
            <tbody className="divide-border divide-y">{children}</tbody>
          ),
          tr: ({ children }) => (
            <tr className="border-border border-b last:border-b-0">
              {children}
            </tr>
          ),
          th: ({ children }) => (
            <th className="px-2.5 py-1.5 font-medium">{withCites(children)}</th>
          ),
          td: ({ children }) => (
            <td className="px-2.5 py-1.5 align-top">{withCites(children)}</td>
          ),
          del: ({ children }) => (
            <del className="opacity-70">{withCites(children)}</del>
          ),
        }}
      >
        {source}
      </ReactMarkdown>
      {streaming && (
        <span
          aria-hidden="true"
          className="bg-foreground/70 ml-0.5 inline-block h-3.5 w-1.5 animate-pulse align-middle"
        />
      )}
    </div>
  );
}

/** Live streaming assistant bubble before the final message is saved. */
export function StreamingAnswer({
  text,
  cites,
  actions,
  statusText,
}: {
  text: string;
  cites: readonly ChatCite[];
  actions: CiteActions;
  statusText: string;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-1.5" data-testid="meeting-ask-streaming">
      {text ? (
        <AskMarkdown source={text} cites={cites} actions={actions} streaming />
      ) : (
        <p className="text-muted-foreground m-0 text-[12.5px]">{statusText}</p>
      )}
    </div>
  );
}

function ActionProposalCard({
  block,
  onAction,
}: {
  block: ChatActionProposalBlock;
  onAction?: ActionCardHandlers;
}): React.JSX.Element {
  const { t } = useTranslation();
  const act = block.action;
  const busy = onAction?.busyActionId === block.id;

  let icon = (
    <CheckSquare
      className="text-muted-foreground size-4 shrink-0"
      aria-hidden="true"
    />
  );
  let label = "";
  let detail = "";

  switch (act.type) {
    case "set_action_item_done":
      icon = (
        <CheckSquare
          className="text-muted-foreground size-4 shrink-0"
          aria-hidden="true"
        />
      );
      label = act.done
        ? t("meetings.ask.action.markDone")
        : t("meetings.ask.action.reopenItem");
      detail = act.task;
      break;
    case "set_meeting_tags": {
      icon = (
        <Tag
          className="text-muted-foreground size-4 shrink-0"
          aria-hidden="true"
        />
      );
      label = t("meetings.ask.action.updateTags");
      const parts: string[] = [];
      if (act.add.length > 0) parts.push(`+${act.add.join(", +")}`);
      if (act.remove.length > 0) parts.push(`-${act.remove.join(", -")}`);
      const title = act.meeting_title ?? t("meetings.ask.untitled");
      detail = `${title} · ${parts.join(" ")}`;
      break;
    }
    case "move_meeting": {
      icon = (
        <FolderInput
          className="text-muted-foreground size-4 shrink-0"
          aria-hidden="true"
        />
      );
      label = t("meetings.ask.action.moveMeeting", {
        count: act.meeting_ids.length,
      });
      const target =
        act.create_folder_name ??
        act.folder_name ??
        t("meetings.ask.action.unfiled");
      detail = `${act.meeting_titles.join(", ")} -> ${target}`;
      break;
    }
    case "rename_meeting":
      icon = (
        <Pencil
          className="text-muted-foreground size-4 shrink-0"
          aria-hidden="true"
        />
      );
      label = t("meetings.ask.action.renameMeeting");
      detail = `${act.current_title ?? t("meetings.ask.untitled")} -> ${act.new_title}`;
      break;
    case "rename_speaker": {
      icon = (
        <UserRoundPen
          className="text-muted-foreground size-4 shrink-0"
          aria-hidden="true"
        />
      );
      const from = act.current_name ?? act.speaker_label;
      if (act.merged_into) {
        label = t("meetings.ask.action.mergeSpeaker");
        detail = `${from} -> ${act.merged_into_name ?? act.merged_into}`;
      } else {
        label = t("meetings.ask.action.renameSpeaker");
        detail = `${from} -> ${act.display_name ?? ""}`;
      }
      break;
    }
  }

  const showControls =
    (block.status === "pending" || block.status === "failed") && onAction;

  return (
    <div
      className="border-border bg-muted/35 flex flex-col gap-2 rounded-lg border p-2.5 text-[12.5px]"
      data-testid="meeting-ask-action-card"
      data-status={block.status}
    >
      <div className="flex items-start gap-2">
        <div className="mt-0.5">{icon}</div>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-foreground font-medium">{label}</span>
            {block.status === "applied" && (
              <span
                className="border-border bg-background text-foreground inline-flex items-center gap-1 rounded border px-1.5 py-0.5 text-[10.5px] font-medium"
                data-testid={
                  block.auto_applied
                    ? "meeting-ask-action-auto-applied"
                    : "meeting-ask-action-applied"
                }
              >
                <Check className="size-3" aria-hidden="true" />
                {block.auto_applied
                  ? t("meetings.ask.action.autoApplied")
                  : t("meetings.ask.action.applied")}
              </span>
            )}
            {block.status === "dismissed" && (
              <span
                className="text-muted-foreground text-[11px]"
                data-testid="meeting-ask-action-dismissed"
              >
                {t("meetings.ask.action.dismissed")}
              </span>
            )}
          </div>
          <p className="text-muted-foreground m-0 mt-0.5 break-words text-[12px]">
            {detail}
          </p>
        </div>
      </div>

      {block.status === "failed" && block.error && (
        <p className="text-destructive m-0 text-[11.5px]" role="alert">
          {block.error}
        </p>
      )}

      {showControls && (
        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            size="xs"
            disabled={busy}
            onClick={() => onAction.apply(block.id)}
            data-testid="meeting-ask-action-apply"
          >
            {block.status === "failed"
              ? t("meetings.ask.action.retry")
              : t("meetings.ask.action.apply")}
          </Button>
          {block.project_folder_id && block.project_folder_name && (
            <Button
              variant="outline"
              size="xs"
              disabled={busy}
              onClick={() =>
                onAction.apply(block.id, { alwaysAllowFolder: true })
              }
              data-testid="meeting-ask-action-always"
            >
              {t("meetings.ask.action.alwaysAllow", {
                project: block.project_folder_name,
              })}
            </Button>
          )}
          <Button
            variant="ghost"
            size="xs"
            disabled={busy}
            onClick={() => onAction.dismiss(block.id)}
            data-testid="meeting-ask-action-dismiss"
          >
            {t("meetings.ask.action.dismiss")}
          </Button>
        </div>
      )}
    </div>
  );
}

function Block({
  block,
  cites,
  actions,
  onWiden,
  clarify,
  onAction,
}: {
  block: ChatBlock;
  cites: ChatCite[];
  actions: CiteActions;
  onWiden?: (wider: ChatWider) => void;
  clarify?: ClarifyActions;
  onAction?: ActionCardHandlers;
}): React.JSX.Element | null {
  const { t } = useTranslation();
  switch (block.kind) {
    case "markdown":
      return (
        <AskMarkdown source={block.text} cites={cites} actions={actions} />
      );
    case "text":
      return (
        <div data-testid="meeting-ask-block-text">
          <p className="m-0 break-words whitespace-pre-wrap">{block.text}</p>
          <CiteRow
            cites={citesForLabels(block.cites, cites)}
            actions={actions}
          />
        </div>
      );
    case "list": {
      const more = block.total - block.items.length;
      // A research list is grouped by meeting: a small heading where the meeting changes.
      const grouped = block.items.some((i) => i.raised != null);
      return (
        <div data-testid="meeting-ask-block-list">
          <p className="text-muted-foreground m-0 mb-1 text-[11.5px]">
            {t(`meetings.ask.list.${block.list}`, { count: block.total })}
          </p>
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {block.items.map((item, i) => (
              <Fragment
                // The server gives no stable id for every item.
                key={`${item.item_id ?? item.meeting_id ?? "x"}-${i}`}
              >
                {grouped &&
                  item.meeting_title &&
                  item.meeting_title !== block.items[i - 1]?.meeting_title && (
                    <li
                      className="text-muted-foreground mt-1 text-[11.5px] font-medium"
                      data-testid="meeting-ask-list-group"
                    >
                      {item.meeting_title}
                    </li>
                  )}
                <ListItemRow
                  item={item}
                  showDone={block.list === "action_items"}
                  cites={cites}
                  actions={actions}
                />
              </Fragment>
            ))}
          </ul>
          {more > 0 && (
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <span
                className="text-muted-foreground text-[11.5px]"
                data-testid="meeting-ask-list-more"
              >
                {t("meetings.ask.listMore", { count: more })}
              </span>
              {clarify?.showAll && (
                <Button
                  variant="outline"
                  size="sm"
                  className="h-auto py-1"
                  onClick={() => clarify.showAll?.()}
                  data-testid="meeting-ask-show-all"
                >
                  {t("meetings.ask.showAll")}
                </Button>
              )}
            </div>
          )}
        </div>
      );
    }
    case "count":
      return (
        <div
          className="flex items-baseline gap-2"
          data-testid="meeting-ask-block-count"
        >
          <span className="text-foreground text-2xl font-semibold tabular-nums">
            {block.n}
          </span>
          <span className="text-muted-foreground">
            {t(`meetings.ask.count.${block.what}`, { count: block.n })}
          </span>
        </div>
      );
    case "status":
      return (
        <div data-testid="meeting-ask-block-status">
          {block.bullets.length > 0 && (
            <ul className="m-0 list-disc pl-5">
              {block.bullets.map((b) => (
                <li key={b} className="break-words">
                  {b}
                </li>
              ))}
            </ul>
          )}
          <p className="text-muted-foreground m-0 mt-1 text-[11.5px]">
            {t("meetings.ask.statusCounts", {
              actions: block.open_actions,
              questions: block.open_questions,
            })}
          </p>
        </div>
      );
    case "not_found":
      return (
        <div
          className="border-border bg-muted/40 flex flex-col gap-1 rounded-lg border border-dashed p-3"
          data-testid="meeting-ask-block-not-found"
        >
          <p className="m-0">
            {t(
              block.reason === "no_sources"
                ? block.scope.kind === "all"
                  ? "meetings.ask.notFound.noSourcesAll"
                  : block.scope.kind === "folder"
                    ? "meetings.ask.notFound.noSourcesFolder"
                    : "meetings.ask.notFound.noSourcesMeeting"
                : `meetings.ask.notFound.${block.reason}`,
            )}
          </p>
          {block.searched !== undefined && (
            <p
              className="text-muted-foreground m-0 text-[11.5px]"
              data-testid="meeting-ask-searched"
            >
              {block.scope.kind === "meeting"
                ? t("meetings.ask.notFound.searchedMeeting")
                : block.scope.kind === "folder"
                  ? t("meetings.ask.notFound.searchedFolder", {
                      count: block.searched,
                    })
                  : t("meetings.ask.notFound.searchedAll", {
                      count: block.searched,
                    })}
            </p>
          )}
          {block.wider && onWiden && (
            <div className="mt-2 flex flex-col items-start gap-1">
              <p className="text-muted-foreground m-0 text-[11.5px]">
                {t("meetings.ask.widenAsk")}
              </p>
              <Button
                variant="outline"
                size="sm"
                className="h-auto max-w-full py-1 whitespace-normal"
                onClick={() => block.wider && onWiden(block.wider)}
                data-testid="meeting-ask-widen"
                data-wider={block.wider.kind}
              >
                {block.wider.kind === "folder"
                  ? t("meetings.ask.widenFolder", { name: block.wider.name })
                  : t("meetings.ask.widenAll")}
              </Button>
            </div>
          )}
          {block.nearest.length > 0 && (
            <>
              <p className="text-muted-foreground m-0 mt-1.5 text-[11.5px]">
                {t("meetings.ask.nearest")}
              </p>
              <CiteRow cites={block.nearest} actions={actions} />
            </>
          )}
        </div>
      );
    case "read_only":
      return (
        <p className="m-0" data-testid="meeting-ask-block-read-only">
          {t("meetings.ask.readOnly")}
        </p>
      );
    case "clarify": {
      const answered = clarify === undefined;
      const question =
        block.why === "intent"
          ? t("meetings.ask.clarify.intent")
          : block.subject
            ? t(`meetings.ask.clarify.${block.why}`, {
                subject: block.subject,
              })
            : t(
                block.why === "scope"
                  ? "meetings.ask.clarify.scopeAny"
                  : "meetings.ask.clarify.personAny",
              );
      return (
        <div
          data-testid="meeting-ask-block-clarify"
          data-answered={answered ? "true" : "false"}
          className={cn(answered && "opacity-60")}
        >
          <p className="m-0">{question}</p>
          <div className="mt-2 flex flex-wrap gap-1.5">
            {block.options.map((o) => (
              <Button
                key={o.ask}
                variant="outline"
                size="sm"
                className="h-auto max-w-full py-1 whitespace-normal"
                disabled={answered}
                onClick={() => clarify?.pick(o.ask)}
                data-testid="meeting-ask-clarify-option"
              >
                {o.key ? t(`meetings.ask.clarify.${o.key}`) : o.label}
              </Button>
            ))}
            <Button
              variant="ghost"
              size="sm"
              className="text-muted-foreground h-auto py-1"
              disabled={answered}
              onClick={() => clarify?.anyway()}
              data-testid="meeting-ask-clarify-anyway"
            >
              {t("meetings.ask.clarify.anyway")}
            </Button>
          </div>
        </div>
      );
    }
    case "action_proposal":
      return (
        <ActionProposalCard block={block} {...(onAction ? { onAction } : {})} />
      );
    default:
      return null;
  }
}

type TextBlock = Extract<ChatBlock, { kind: "text" }>;

/** The blocks of an answer in order. A run of bullet blocks is one list. */
type Group =
  | { kind: "block"; block: ChatBlock }
  | { kind: "bullets"; blocks: TextBlock[] };

function groupBlocks(blocks: readonly ChatBlock[]): Group[] {
  const out: Group[] = [];
  for (const block of blocks) {
    const last = out.at(-1);
    if (block.kind === "text" && block.bullet) {
      if (last?.kind === "bullets") last.blocks.push(block);
      else out.push({ kind: "bullets", blocks: [block] });
    } else {
      out.push({ kind: "block", block });
    }
  }
  return out;
}

/** The bullets of a lead-plus-bullets answer, each with its own cites. */
function BulletList({
  blocks,
  cites,
  actions,
}: {
  blocks: TextBlock[];
  cites: ChatCite[];
  actions: CiteActions;
}): React.JSX.Element {
  return (
    <ul
      className="m-0 flex list-disc flex-col gap-2 pl-5"
      data-testid="meeting-ask-bullets"
    >
      {blocks.map((b, i) => (
        <li
          // Blocks have no id. The list does not change after the answer.
          key={i}
          className="break-words"
          data-testid="meeting-ask-block-text"
        >
          <span className="whitespace-pre-wrap">{b.text}</span>
          <CiteRow cites={citesForLabels(b.cites, cites)} actions={actions} />
        </li>
      ))}
    </ul>
  );
}

/** The answer of the assistant: its blocks, copy & sources footer. */
export function AskAnswer({
  message,
  actions,
  onWiden,
  onClarify,
  onAction,
  scopeNote,
}: {
  message: ChatMessage;
  actions: CiteActions;
  /** Set on the last answer only, while no turn runs. */
  onClarify?: ClarifyActions;
  /** Set on the last answer only: the user may ask one step wider. */
  onWiden?: (wider: ChatWider) => void;
  /** Action proposal card handlers (apply, always allow, dismiss). */
  onAction?: ActionCardHandlers;
  /** "Searched in: ..." when the answer came from a wider scope. */
  scopeNote?: string | null;
}): React.JSX.Element {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const blocks = answerBlocks(message);
  const parts = summarizeTrace(message.trace);
  const research = researchTrail(message.trace);
  const dropped = message.trace?.sources_dropped.length ?? 0;
  const isMarkdown = blocks.some((b) => b.kind === "markdown");
  const copySource = stripCiteMarkersForCopy(
    message.content ||
      blocks
        .flatMap((b) =>
          b.kind === "markdown" || b.kind === "text" ? [b.text] : [],
        )
        .join("\n"),
  );
  const copy = (): void => {
    if (!copySource) return;
    void navigator.clipboard?.writeText(copySource).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };
  return (
    <div className="flex flex-col gap-2" data-testid="meeting-ask-answer">
      {groupBlocks(blocks).map((g, i) =>
        g.kind === "bullets" ? (
          <BulletList
            // Groups have no id. The list does not change after the answer.
            key={i}
            blocks={g.blocks}
            cites={message.cites}
            actions={actions}
          />
        ) : (
          <Block
            key={i}
            block={g.block}
            cites={message.cites}
            actions={actions}
            {...(onWiden ? { onWiden } : {})}
            {...(onClarify ? { clarify: onClarify } : {})}
            {...(onAction ? { onAction } : {})}
          />
        ),
      )}
      {scopeNote && (
        <p
          className="text-muted-foreground m-0 text-[11.5px]"
          data-testid="meeting-ask-scope-note"
        >
          {scopeNote}
        </p>
      )}
      {isMarkdown && (copySource || message.cites.length > 0) && (
        <div className="text-muted-foreground flex flex-wrap items-center gap-3 text-[11px]">
          {copySource && (
            <button
              type="button"
              onClick={copy}
              data-testid="meeting-ask-copy"
              className="hover:text-foreground inline-flex items-center gap-1 transition-colors"
            >
              {copied ? (
                <Check className="size-3" aria-hidden="true" />
              ) : (
                <Copy className="size-3" aria-hidden="true" />
              )}
              <span>
                {copied ? t("meetings.ask.copied") : t("meetings.ask.copy")}
              </span>
            </button>
          )}
          {message.cites.length > 0 && (
            <details className="group" data-testid="meeting-ask-sources">
              <summary className="hover:text-foreground cursor-pointer select-none">
                {t("meetings.ask.sourcesCount", {
                  count: message.cites.length,
                })}
              </summary>
              <CiteRow cites={message.cites} actions={actions} />
            </details>
          )}
        </div>
      )}
      {!isMarkdown && research && (
        <p
          className="text-muted-foreground m-0 text-[12.5px]"
          data-testid="meeting-ask-research-trail"
        >
          {[
            t("meetings.ask.trailResearch.meetings", {
              count: research.meetings,
            }),
            t("meetings.ask.trailResearch.searches", {
              count: research.searches,
            }),
            ...(research.open_leads.length > 0
              ? [
                  t("meetings.ask.trailResearch.notFound", {
                    what: notFoundLeads(research),
                  }),
                ]
              : []),
          ].join(" · ")}
        </p>
      )}
      {!isMarkdown && message.trace && (
        <details
          className="text-muted-foreground text-[11.5px]"
          data-testid="meeting-ask-trail"
        >
          <summary className="cursor-pointer select-none">
            {t("meetings.ask.trailTitle")}
          </summary>
          <p className="m-0 mt-1">
            {parts.length === 0
              ? t("meetings.ask.trailNone")
              : parts
                  .map((p) =>
                    t(`meetings.ask.trail.${p.key}`, { count: p.count }),
                  )
                  .join(", ")}
            {dropped > 0 && (
              <>
                {". "}
                {t("meetings.ask.trailDropped", { count: dropped })}
              </>
            )}
          </p>
          {research && (
            <p className="m-0 mt-1" data-testid="meeting-ask-research-details">
              {t("meetings.ask.trailResearch.rounds", {
                iterations: research.iterations,
                max: research.max_iter,
              })}{" "}
              {t(`meetings.ask.trailResearch.stop.${research.done}`, {
                max: research.max_iter,
              })}
            </p>
          )}
        </details>
      )}
    </div>
  );
}
