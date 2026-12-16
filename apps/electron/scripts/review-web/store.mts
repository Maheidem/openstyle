import crypto from "node:crypto";
import fs from "node:fs";
import fsp from "node:fs/promises";
import path from "node:path";

export type ReviewCategory =
  | "visual-ds"
  | "ux-flow"
  | "copy"
  | "missing"
  | "approved";

export type ReviewPriority = "normal" | "blocker";
export type ReviewStatus = "open" | "resolved";

export interface ReviewReply {
  id: string;
  author: string;
  body: string;
  createdAt: string;
}

export interface ReviewAnchor {
  selector: string;
  reactComponents: string[];
  textSnippet: string;
  relX: number;
  relY: number;
  box?: { relX: number; relY: number; relW: number; relH: number } | null;
  fallbackViewport: { x: number; y: number };
}

export interface ReviewContext {
  windowEntry: string;
  urlPath: string;
  scenario: string;
  theme: "light" | "dark";
  locale: string;
  viewport: { width: number; height: number };
}

export interface ReviewComment {
  id: string;
  number: number;
  author: string;
  category: ReviewCategory;
  priority: ReviewPriority;
  status: ReviewStatus;
  body: string;
  context: ReviewContext;
  anchor: ReviewAnchor;
  replies: ReviewReply[];
  createdAt: string;
  resolvedAt: string | null;
}

export type ReviewLogEvent =
  | { op: "create"; ts: string; comment: ReviewComment }
  | { op: "reply"; ts: string; id: string; reply: ReviewReply }
  | {
      op: "status";
      ts: string;
      id: string;
      status: ReviewStatus;
      resolvedAt: string | null;
    }
  | { op: "delete"; ts: string; id: string };

export interface CreateCommentInput {
  author: string;
  category: ReviewCategory;
  priority: ReviewPriority;
  body: string;
  context: ReviewContext;
  anchor: ReviewAnchor;
}

export interface PatchCommentInput {
  status?: ReviewStatus;
  reply?: { author: string; body: string };
}

/**
 * Append-only JSONL review comment store with a single-writer serialized queue.
 * Safe against concurrent HTTP requests and preserves full event history in
 * `.proto/review-comments.jsonl` (gitignored).
 */
export class ReviewCommentStore {
  private readonly filePath: string;
  private queue: Promise<unknown> = Promise.resolve();
  private comments = new Map<string, ReviewComment>();
  private maxNumber = 0;

  constructor(filePath: string) {
    this.filePath = filePath;
    this.loadSync();
  }

  private loadSync(): void {
    this.comments.clear();
    this.maxNumber = 0;
    if (!fs.existsSync(this.filePath)) return;
    const raw = fs.readFileSync(this.filePath, "utf8");
    for (const line of raw.split("\n")) {
      const trimmed = line.trim();
      if (!trimmed) continue;
      let ev: ReviewLogEvent;
      try {
        ev = JSON.parse(trimmed) as ReviewLogEvent;
      } catch {
        continue;
      }
      this.applyEvent(ev);
    }
  }

  private applyEvent(ev: ReviewLogEvent): void {
    if (ev.op === "create") {
      this.comments.set(ev.comment.id, {
        ...ev.comment,
        replies: [...(ev.comment.replies || [])],
      });
      if (ev.comment.number > this.maxNumber) {
        this.maxNumber = ev.comment.number;
      }
    } else if (ev.op === "reply") {
      const target = this.comments.get(ev.id);
      if (target) target.replies.push(ev.reply);
    } else if (ev.op === "status") {
      const target = this.comments.get(ev.id);
      if (target) {
        target.status = ev.status;
        target.resolvedAt = ev.resolvedAt;
      }
    } else if (ev.op === "delete") {
      this.comments.delete(ev.id);
    }
  }

  private enqueue<T>(fn: () => Promise<T>): Promise<T> {
    const next = this.queue.then(fn, fn);
    this.queue = next.then(
      () => undefined,
      () => undefined,
    );
    return next;
  }

  private async appendEvent(ev: ReviewLogEvent): Promise<void> {
    await fsp.mkdir(path.dirname(this.filePath), { recursive: true });
    await fsp.appendFile(this.filePath, `${JSON.stringify(ev)}\n`, "utf8");
    this.applyEvent(ev);
  }

  list(): ReviewComment[] {
    return [...this.comments.values()].sort((a, b) => a.number - b.number);
  }

  create(input: CreateCommentInput): Promise<ReviewComment> {
    return this.enqueue(async () => {
      const now = new Date().toISOString();
      const comment: ReviewComment = {
        id: `cmt_${crypto.randomBytes(6).toString("hex")}`,
        number: this.maxNumber + 1,
        author: input.author.trim().slice(0, 60) || "Reviewer",
        category: input.category,
        priority: input.priority,
        status: "open",
        body: input.body.trim().slice(0, 4000),
        context: input.context,
        anchor: input.anchor,
        replies: [],
        createdAt: now,
        resolvedAt: null,
      };
      await this.appendEvent({ op: "create", ts: now, comment });
      return comment;
    });
  }

  patch(id: string, input: PatchCommentInput): Promise<ReviewComment | null> {
    return this.enqueue(async () => {
      const existing = this.comments.get(id);
      if (!existing) return null;
      const now = new Date().toISOString();
      if (input.reply?.body.trim()) {
        const reply: ReviewReply = {
          id: `rep_${crypto.randomBytes(5).toString("hex")}`,
          author: input.reply.author.trim().slice(0, 60) || "Reviewer",
          body: input.reply.body.trim().slice(0, 4000),
          createdAt: now,
        };
        await this.appendEvent({ op: "reply", ts: now, id, reply });
      }
      if (input.status === "open" || input.status === "resolved") {
        await this.appendEvent({
          op: "status",
          ts: now,
          id,
          status: input.status,
          resolvedAt: input.status === "resolved" ? now : null,
        });
      }
      return this.comments.get(id) ?? null;
    });
  }

  remove(id: string): Promise<boolean> {
    return this.enqueue(async () => {
      if (!this.comments.has(id)) return false;
      const now = new Date().toISOString();
      await this.appendEvent({ op: "delete", ts: now, id });
      return true;
    });
  }

  exportOpenMarkdown(): string {
    const open = this.list().filter((c) => c.status === "open");
    const lines: string[] = [
      `# Openstyle Review Comments (${open.length} open)`,
      "",
    ];
    if (open.length === 0) {
      lines.push("No open comments.");
      return `${lines.join("\n")}\n`;
    }
    const grouped = new Map<string, ReviewComment[]>();
    for (const c of open) {
      const key = `${c.context.windowEntry} · ${c.context.urlPath}`;
      const bucket = grouped.get(key) ?? [];
      bucket.push(c);
      grouped.set(key, bucket);
    }
    for (const [route, items] of grouped) {
      lines.push(`## ${route}`);
      lines.push("");
      for (const c of items) {
        const prio = c.priority === "blocker" ? " [BLOCKER]" : "";
        const comp =
          c.anchor.reactComponents.slice(0, 3).join(" > ") || c.anchor.selector;
        lines.push(
          `- **#${c.number}${prio}** (${c.author} · \`${c.category}\` · ${c.context.theme} · ${c.context.locale}): ${c.body}`,
        );
        lines.push(
          `  - Anchor: \`${comp}\` (\`${c.anchor.selector}\`)${c.anchor.textSnippet ? ` — "${c.anchor.textSnippet}"` : ""}`,
        );
        for (const r of c.replies) {
          lines.push(`  - Reply (${r.author}): ${r.body}`);
        }
      }
      lines.push("");
    }
    return `${lines.join("\n")}\n`;
  }
}
