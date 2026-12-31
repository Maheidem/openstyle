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
  /** Stable selector (data-testid, id, data-slot, or deterministic path). */
  selector: string;
  /** Closest React component stack extracted from DOM fiber. */
  reactComponents: string[];
  /** Optional text excerpt to help humans/agents recognize the target. */
  textSnippet: string;
  /** Click offset normalized (0..1) inside the element's bounding rect. */
  relX: number;
  relY: number;
  /** Optional drag highlight box normalized (0..1) inside the element's rect. */
  box?: { relX: number; relY: number; relW: number; relH: number } | null;
  /** Fallback viewport coordinates if target element is currently unmounted. */
  fallbackViewport: { x: number; y: number };
}

export interface ReviewContext {
  /** HTML entry ("dashboard" | "pill" | "tray-popover" | "chat-bubble"). */
  windowEntry: string;
  /** Full SPA pathname + search (e.g. "/meetings?meeting=meet_extra_0"). */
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

export interface ReviewMeta {
  scenario: string;
  scenarios: { id: string; description: string; route: string }[];
}
