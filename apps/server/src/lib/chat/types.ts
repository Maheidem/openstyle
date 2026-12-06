import type {
  ChatBlock,
  ChatCite,
  ChatScope,
  ChatStreamEvent,
  ChatTrace,
} from "@openstyle/validations";

/** The fixed scope of a turn. */
export interface TurnScope {
  kind: "meeting" | "folder" | "all";
  id: string | null;
}

/** One source registered for a turn, referenced by label `S1..Sn`. */
export interface Source {
  label: string;
  kind: ChatCite["kind"];
  meetingId: string;
  title: string | null;
  startedAt: number | null;
  startMs: number | null;
  endMs: number | null;
  itemId: string | null;
  text: string;
  citeText?: string;
}

/** Per-turn source map. Labels are `S1..Sn` in insertion order. */
export class SourceMap {
  /** Segments inside each transcript source, used to refine cite timestamps. */
  readonly segments = new Map<string, { startMs: number; text: string }[]>();

  private readonly byLabel = new Map<string, Source>();
  private counter = 0;

  /** Adds a source (deduping identical entries) and returns it with its label. */
  add(s: Omit<Source, "label">): Source {
    for (const existing of this.byLabel.values()) {
      if (
        existing.kind === s.kind &&
        existing.meetingId === s.meetingId &&
        existing.startMs === s.startMs &&
        existing.itemId === s.itemId &&
        existing.text === s.text
      ) {
        return existing;
      }
    }
    const label = `S${++this.counter}`;
    const src: Source = { ...s, label };
    this.byLabel.set(label, src);
    return src;
  }

  get(label: string): Source | undefined {
    return this.byLabel.get(label);
  }

  all(): Source[] {
    return [...this.byLabel.values()];
  }

  get size(): number {
    return this.byLabel.size;
  }

  toCite(label: string): ChatCite | null {
    const s = this.byLabel.get(label);
    if (!s) return null;
    return {
      label: s.label,
      kind: s.kind,
      meeting_id: s.meetingId,
      title: s.title,
      started_at: s.startedAt,
      start_ms: s.startMs,
      item_id: s.itemId,
      text: (s.citeText ?? s.text).slice(0, 320),
    };
  }

  allCites(): ChatCite[] {
    const out: ChatCite[] = [];
    for (const s of this.byLabel.values()) {
      const c = this.toCite(s.label);
      if (c) out.push(c);
    }
    return out;
  }
}

export interface TurnResult {
  blocks: ChatBlock[];
  content: string;
  cites: ChatCite[];
  trace: ChatTrace;
  modelId: string | null;
  provider: string | null;
  runId: string | null;
  ms: number;
}

export type { ChatScope, ChatStreamEvent };
