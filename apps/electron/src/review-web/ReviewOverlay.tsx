import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  captureAnchor,
  getReactComponentChain,
  resolveAnchorElement,
  resolveAnchorPosition,
} from "./anchor";
import type {
  ReviewAnchor,
  ReviewCategory,
  ReviewComment,
  ReviewMeta,
  ReviewPriority,
} from "./types";

const POLL_INTERVAL_MS = 3000;
const AUTHOR_STORAGE_KEY = "openstyle_review_author";
const PENDING_JUMP_KEY = "openstyle_review_jump_id";

const CATEGORY_LABELS: Record<ReviewCategory, string> = {
  "visual-ds": "Visual / DS",
  "ux-flow": "UX / Fluxo",
  copy: "Copy",
  missing: "Falta algo",
  approved: "Aprovado",
};

function detectWindowEntry(): string {
  const p = window.location.pathname;
  if (p.endsWith("pill.html")) return "pill";
  if (p.endsWith("tray-popover.html")) return "tray-popover";
  if (p.endsWith("chat-bubble.html")) return "chat-bubble";
  return "dashboard";
}

function getCurrentTheme(): "light" | "dark" {
  return document.documentElement.classList.contains("dark") ? "dark" : "light";
}

function applyTheme(next: "light" | "dark"): void {
  localStorage.setItem("theme", next);
  document.documentElement.classList.toggle("dark", next === "dark");
  document.documentElement.style.colorScheme = next;
}

function getCurrentLocale(): string {
  return (localStorage.getItem("i18nextLng") || "en").slice(0, 2);
}

/** Pure self-contained CSS inside Shadow DOM (zero Tailwind v4 leakage). */
export const OVERLAY_CSS = `
:host {
  all: initial;
  position: fixed;
  inset: 0;
  z-index: 2147483640;
  pointer-events: none;
  font-family: "Urbanist", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  color: #1D2129;
}
* { box-sizing: border-box; }
button, input, textarea, select { font-family: inherit; }

.rw-bar {
  position: fixed;
  bottom: 14px;
  right: 16px;
  pointer-events: auto;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  padding: 6px 8px;
  border-radius: 999px;
  background: rgba(25, 24, 26, 0.96);
  color: #F5F1E4;
  border: 1px solid rgba(245, 241, 228, 0.16);
  box-shadow: 0 12px 32px rgba(0, 0, 0, 0.34);
  font-size: 12px;
}
.rw-bar.collapsed { padding: 5px 8px; }
.rw-brand {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 0 6px 0 4px;
  font-family: "JetBrains Mono", ui-monospace, monospace;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: #F5F1E4;
}
.rw-coral { width: 7px; height: 7px; border-radius: 999px; background: #E4574D; display: inline-block; }
.rw-sep { width: 1px; height: 18px; background: rgba(245, 241, 228, 0.16); margin: 0 2px; }
.rw-btn {
  height: 28px;
  padding: 0 10px;
  border-radius: 999px;
  border: 1px solid rgba(245, 241, 228, 0.18);
  background: transparent;
  color: #F5F1E4;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  gap: 5px;
}
.rw-btn:hover { background: rgba(245, 241, 228, 0.12); }
.rw-btn.active {
  background: #2563EB;
  border-color: #2563EB;
  color: #FFFFFF;
}
.rw-btn.coral {
  background: #C5352C;
  border-color: #C5352C;
  color: #FFFFFF;
}
.rw-select {
  height: 28px;
  padding: 0 8px;
  border-radius: 999px;
  border: 1px solid rgba(245, 241, 228, 0.18);
  background: #25252A;
  color: #F5F1E4;
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
  outline: none;
}

.rw-mode-banner {
  position: fixed;
  top: 10px;
  left: 50%;
  transform: translateX(-50%);
  pointer-events: auto;
  background: #2563EB;
  color: #FFFFFF;
  padding: 6px 14px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  gap: 10px;
  box-shadow: 0 8px 24px rgba(37, 99, 235, 0.35);
}
.rw-mode-banner button {
  border: 1px solid rgba(255,255,255,0.35);
  background: rgba(255,255,255,0.14);
  color: #FFFFFF;
  border-radius: 999px;
  padding: 2px 9px;
  font-size: 11px;
  font-weight: 600;
  cursor: pointer;
}

.rw-hover-box {
  position: fixed;
  pointer-events: none;
  border: 1.5px solid #2563EB;
  background: rgba(37, 99, 235, 0.08);
  border-radius: 6px;
}
.rw-hover-label {
  position: absolute;
  top: -20px;
  left: 0;
  background: #2563EB;
  color: #FFFFFF;
  font-family: "JetBrains Mono", ui-monospace, monospace;
  font-size: 10px;
  font-weight: 600;
  padding: 1px 6px;
  border-radius: 4px;
  white-space: nowrap;
}

.rw-drag-box {
  position: fixed;
  pointer-events: none;
  border: 2px dashed #2563EB;
  background: rgba(37, 99, 235, 0.14);
  border-radius: 6px;
}

.rw-pin {
  position: fixed;
  pointer-events: auto;
  transform: translate(-50%, -50%);
  width: 26px;
  height: 26px;
  border-radius: 999px 999px 999px 4px;
  background: #2563EB;
  color: #FFFFFF;
  border: 2px solid #FFFFFF;
  font-family: "JetBrains Mono", ui-monospace, monospace;
  font-size: 11px;
  font-weight: 700;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  box-shadow: 0 4px 12px rgba(29, 33, 41, 0.28);
}
.rw-pin.blocker { background: #C5352C; }
.rw-pin.resolved { background: #15803D; opacity: 0.72; }
.rw-pin.pulsing {
  animation: rwPulse 1.1s ease-in-out 3;
}
@keyframes rwPulse {
  0%, 100% { transform: translate(-50%, -50%) scale(1); }
  50% { transform: translate(-50%, -50%) scale(1.28); }
}

.rw-pin-box {
  position: fixed;
  pointer-events: none;
  border: 1.5px solid #2563EB;
  background: rgba(37, 99, 235, 0.08);
  border-radius: 6px;
}
.rw-pin-box.blocker { border-color: #C5352C; background: rgba(197, 53, 44, 0.08); }

.rw-composer {
  position: fixed;
  pointer-events: auto;
  width: 320px;
  background: #FFFFFF;
  color: #1D2129;
  border: 1px solid #CFD5DD;
  border-radius: 12px;
  padding: 12px;
  box-shadow: 0 12px 32px rgba(29, 33, 41, 0.22);
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.rw-composer-meta {
  font-family: "JetBrains Mono", ui-monospace, monospace;
  font-size: 10px;
  color: #4E5563;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.rw-textarea {
  width: 100%;
  min-height: 76px;
  padding: 8px 10px;
  border-radius: 8px;
  border: 1.5px solid #2563EB;
  font-size: 13px;
  line-height: 1.45;
  color: #1D2129;
  background: #FFFFFF;
  resize: vertical;
  outline: none;
}
.rw-row { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.rw-row-between { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.rw-light-select {
  height: 28px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid #CFD5DD;
  background: #F6F7F9;
  color: #1D2129;
  font-size: 11.5px;
  font-weight: 600;
}
.rw-light-btn {
  height: 30px;
  padding: 0 12px;
  border-radius: 999px;
  border: 1px solid #CFD5DD;
  background: #FFFFFF;
  color: #1D2129;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.rw-light-btn.primary {
  background: #1D2129;
  border-color: #1D2129;
  color: #FFFFFF;
}
.rw-light-btn.danger {
  color: #DC2626;
  border-color: #DC2626;
}

.rw-drawer {
  position: fixed;
  top: 0;
  right: 0;
  bottom: 0;
  width: 376px;
  max-width: 92vw;
  pointer-events: auto;
  background: #F6F7F9;
  color: #1D2129;
  border-left: 1px solid #CFD5DD;
  box-shadow: -8px 0 32px rgba(29, 33, 41, 0.16);
  display: flex;
  flex-direction: column;
}
.rw-drawer-head {
  padding: 14px 16px;
  background: #FFFFFF;
  border-bottom: 1px solid #CFD5DD;
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.rw-drawer-title {
  font-family: "Space Grotesk", sans-serif;
  font-size: 17px;
  font-weight: 600;
  margin: 0;
}
.rw-drawer-list {
  flex: 1;
  overflow-y: auto;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.rw-card {
  background: #FFFFFF;
  border: 1px solid #CFD5DD;
  border-radius: 10px;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  cursor: pointer;
}
.rw-card.selected {
  border-color: #2563EB;
  background: #E8F1FC;
}
.rw-badge {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border-radius: 5px;
  font-family: "JetBrains Mono", ui-monospace, monospace;
  font-size: 10px;
  font-weight: 600;
  text-transform: uppercase;
  background: #EEF0F2;
  color: #4E5563;
}
.rw-badge.blocker { background: #FBEAE8; color: #C5352C; }
.rw-badge.resolved { background: #DCFCE7; color: #15803D; }
.rw-badge.blue { background: #E8F1FC; color: #1D4ED8; }
.rw-reply {
  padding: 6px 8px;
  border-radius: 6px;
  background: #F6F7F9;
  border: 1px solid #CFD5DD;
  font-size: 12.5px;
}
`;

interface DraftPin {
  anchor: ReviewAnchor;
  x: number;
  y: number;
}

export function ReviewOverlay({ hostEl }: { hostEl: HTMLElement }) {
  const [collapsed, setCollapsed] = useState(false);
  const [commentMode, setCommentMode] = useState(false);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [comments, setComments] = useState<ReviewComment[]>([]);
  const [meta, setMeta] = useState<ReviewMeta>({
    scenario: "review-full",
    scenarios: [],
  });
  const [author, setAuthor] = useState<string>(
    () => localStorage.getItem(AUTHOR_STORAGE_KEY) || "Marcos",
  );
  const [theme, setTheme] = useState<"light" | "dark">(getCurrentTheme);
  const [locale, setLocale] = useState<string>(getCurrentLocale);
  const [routeKey, setRouteKey] = useState<string>(
    () => `${window.location.pathname}${window.location.search}`,
  );
  const [filterScope, setFilterScope] = useState<"route" | "all">("route");
  const [filterStatus, setFilterStatus] = useState<"open" | "resolved" | "all">(
    "open",
  );
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [pulsingId, setPulsingId] = useState<string | null>(null);
  const [replyDrafts, setReplyDrafts] = useState<Record<string, string>>({});

  // Hover & drag state for Comment Mode
  const [hoverInfo, setHoverInfo] = useState<{
    rect: DOMRect;
    label: string;
  } | null>(null);
  const [dragBox, setDragBox] = useState<{
    left: number;
    top: number;
    width: number;
    height: number;
  } | null>(null);
  const dragStartRef = useRef<{ x: number; y: number; target: Element } | null>(
    null,
  );
  const [draftPin, setDraftPin] = useState<DraftPin | null>(null);
  const [draftBody, setDraftBody] = useState("");
  const [draftCategory, setDraftCategory] =
    useState<ReviewCategory>("visual-ds");
  const [draftPriority, setDraftPriority] = useState<ReviewPriority>("normal");
  const [draftError, setDraftError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const [, setTick] = useState(0);

  const windowEntry = detectWindowEntry();

  const fetchComments = useCallback(async () => {
    try {
      const res = await fetch("/__review/comments", { cache: "no-store" });
      if (!res.ok) return;
      const data = (await res.json()) as { comments: ReviewComment[] };
      setComments(data.comments || []);
    } catch {
      // Network hiccup; next poll retries.
    }
  }, []);

  const fetchMeta = useCallback(async () => {
    try {
      const res = await fetch("/__review/meta", { cache: "no-store" });
      if (!res.ok) return;
      setMeta((await res.json()) as ReviewMeta);
    } catch {
      // Ignore.
    }
  }, []);

  useEffect(() => {
    void fetchMeta();
    void fetchComments();
    const iv = window.setInterval(() => void fetchComments(), POLL_INTERVAL_MS);
    return () => window.clearInterval(iv);
  }, [fetchComments, fetchMeta]);

  // Track SPA route changes + scroll/resize for pin repositioning
  useEffect(() => {
    const syncRoute = () =>
      setRouteKey(`${window.location.pathname}${window.location.search}`);
    const bumpLayout = () => setTick((n) => (n + 1) % 1_000_000);
    const iv = window.setInterval(syncRoute, 400);
    window.addEventListener("popstate", syncRoute);
    window.addEventListener("scroll", bumpLayout, true);
    window.addEventListener("resize", bumpLayout);
    return () => {
      window.clearInterval(iv);
      window.removeEventListener("popstate", syncRoute);
      window.removeEventListener("scroll", bumpLayout, true);
      window.removeEventListener("resize", bumpLayout);
    };
  }, []);

  // Complete pending cross-page jump-to-comment after reload/navigation
  useEffect(() => {
    const pendingId = sessionStorage.getItem(PENDING_JUMP_KEY);
    if (!pendingId || comments.length === 0) return;
    const found = comments.find((c) => c.id === pendingId);
    if (!found) return;
    sessionStorage.removeItem(PENDING_JUMP_KEY);
    setDrawerOpen(true);
    setSelectedId(found.id);
    setPulsingId(found.id);
    const el = resolveAnchorElement(found.anchor);
    el?.scrollIntoView({ behavior: "smooth", block: "center" });
    window.setTimeout(() => setPulsingId(null), 3500);
  }, [comments]);

  // Auto-focus comment textarea whenever a new pin composer opens
  useEffect(() => {
    if (draftPin) {
      window.setTimeout(() => textareaRef.current?.focus(), 0);
    }
  }, [draftPin]);

  // Radix FocusScope & DismissableLayer guards:
  // 1. Bubble-phase stoppers on `hostEl`: let clicks & focus descend freely into
  //    our Shadow DOM so React buttons/inputs work, then stop propagation on the
  //    way up BEFORE reaching `document` where Radix listens.
  // 2. Capture-phase interceptors on `window`: ONLY block events OUTSIDE `hostEl`
  //    while `commentMode` is active so dropping a pin never triggers app buttons
  //    or closes open Radix Dialogs/Popovers.
  useEffect(() => {
    const isInsideOverlay = (e: Event): boolean =>
      typeof e.composedPath === "function" && e.composedPath().includes(hostEl);

    const stopBubbleToDocument = (e: Event) => {
      e.stopPropagation();
    };

    const onPointerDown = (e: PointerEvent) => {
      if (isInsideOverlay(e) || !commentMode) return;
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();
      const target = document.elementFromPoint(e.clientX, e.clientY);
      if (target && target !== hostEl) {
        dragStartRef.current = { x: e.clientX, y: e.clientY, target };
        setDragBox(null);
      }
    };

    const onPointerMove = (e: PointerEvent) => {
      if (!commentMode) return;
      if (dragStartRef.current) {
        const dx = e.clientX - dragStartRef.current.x;
        const dy = e.clientY - dragStartRef.current.y;
        if (Math.abs(dx) > 8 || Math.abs(dy) > 8) {
          setDragBox({
            left: Math.min(dragStartRef.current.x, e.clientX),
            top: Math.min(dragStartRef.current.y, e.clientY),
            width: Math.abs(dx),
            height: Math.abs(dy),
          });
        }
        return;
      }
      if (isInsideOverlay(e)) {
        setHoverInfo(null);
        return;
      }
      const target = document.elementFromPoint(e.clientX, e.clientY);
      if (!target || target === hostEl) {
        setHoverInfo(null);
        return;
      }
      const chain = getReactComponentChain(target);
      const tid = target.getAttribute("data-testid");
      const label = tid
        ? `${chain[0] || target.tagName.toLowerCase()} [${tid}]`
        : chain.slice(0, 2).join(" › ") || target.tagName.toLowerCase();
      setHoverInfo({ rect: target.getBoundingClientRect(), label });
    };

    const onPointerUp = (e: PointerEvent) => {
      if (isInsideOverlay(e) || !commentMode || !dragStartRef.current) return;
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();

      const start = dragStartRef.current;
      dragStartRef.current = null;
      const dx = e.clientX - start.x;
      const dy = e.clientY - start.y;
      const box =
        Math.abs(dx) > 10 || Math.abs(dy) > 10
          ? {
              left: Math.min(start.x, e.clientX),
              top: Math.min(start.y, e.clientY),
              width: Math.abs(dx),
              height: Math.abs(dy),
            }
          : null;
      setDragBox(null);
      const anchor = captureAnchor(start.target, e.clientX, e.clientY, box);
      setDraftPin({
        anchor,
        x: Math.min(window.innerWidth - 340, Math.max(16, e.clientX + 12)),
        y: Math.min(window.innerHeight - 230, Math.max(54, e.clientY + 12)),
      });
      setDraftBody("");
      setDraftError(null);
      setDraftCategory("visual-ds");
      setDraftPriority("normal");
    };

    const onClickBlock = (e: MouseEvent) => {
      if (isInsideOverlay(e) || !commentMode) return;
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();
    };

    const onKeyDown = (e: KeyboardEvent) => {
      const active = document.activeElement;
      const typingInApp =
        active &&
        active !== hostEl &&
        ["INPUT", "TEXTAREA", "SELECT"].includes(active.tagName);
      if (isInsideOverlay(e)) {
        if (e.key === "Escape") {
          setDraftPin(null);
          setCommentMode(false);
        }
        return;
      }
      if (typingInApp) return;
      if (e.key === "c" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        setCommentMode((m) => !m);
      } else if (e.key === "v" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        setCommentMode(false);
      } else if (e.key === "Escape" && (commentMode || draftPin)) {
        e.preventDefault();
        setDraftPin(null);
        setCommentMode(false);
      }
    };

    hostEl.addEventListener("pointerdown", stopBubbleToDocument, false);
    hostEl.addEventListener("mousedown", stopBubbleToDocument, false);
    hostEl.addEventListener("click", stopBubbleToDocument, false);
    hostEl.addEventListener("focusin", stopBubbleToDocument, false);
    hostEl.addEventListener("focusout", stopBubbleToDocument, false);
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("pointermove", onPointerMove, true);
    window.addEventListener("pointerup", onPointerUp, true);
    window.addEventListener("mousedown", onClickBlock, true);
    window.addEventListener("click", onClickBlock, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      hostEl.removeEventListener("pointerdown", stopBubbleToDocument, false);
      hostEl.removeEventListener("mousedown", stopBubbleToDocument, false);
      hostEl.removeEventListener("click", stopBubbleToDocument, false);
      hostEl.removeEventListener("focusin", stopBubbleToDocument, false);
      hostEl.removeEventListener("focusout", stopBubbleToDocument, false);
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("pointermove", onPointerMove, true);
      window.removeEventListener("pointerup", onPointerUp, true);
      window.removeEventListener("mousedown", onClickBlock, true);
      window.removeEventListener("click", onClickBlock, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [commentMode, draftPin, hostEl]);

  const submitNewComment = async () => {
    if (!draftPin || !draftBody.trim() || saving) return;
    setSaving(true);
    setDraftError(null);
    try {
      const res = await fetch("/__review/comments", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          author,
          category: draftCategory,
          priority: draftPriority,
          body: draftBody.trim(),
          context: {
            windowEntry,
            urlPath: routeKey,
            scenario: meta.scenario,
            theme: getCurrentTheme(),
            locale: getCurrentLocale(),
            viewport: {
              width: window.innerWidth,
              height: window.innerHeight,
            },
          },
          anchor: draftPin.anchor,
        }),
      });
      if (!res.ok) {
        setDraftError(`Erro ao salvar (${res.status})`);
        return;
      }
      const created = (await res.json()) as ReviewComment;
      setDraftPin(null);
      setDraftBody("");
      setSelectedId(created.id);
      setDrawerOpen(true);
      await fetchComments();
    } catch (err) {
      setDraftError(`Falha de rede: ${String(err)}`);
    } finally {
      setSaving(false);
    }
  };

  const toggleStatus = async (c: ReviewComment) => {
    const next = c.status === "open" ? "resolved" : "open";
    await fetch(`/__review/comments/${encodeURIComponent(c.id)}`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ status: next }),
    });
    await fetchComments();
  };

  const addReply = async (c: ReviewComment) => {
    const text = (replyDrafts[c.id] || "").trim();
    if (!text) return;
    await fetch(`/__review/comments/${encodeURIComponent(c.id)}`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ reply: { author, body: text } }),
    });
    setReplyDrafts((prev) => ({ ...prev, [c.id]: "" }));
    await fetchComments();
  };

  const deleteComment = async (id: string) => {
    await fetch(`/__review/comments/${encodeURIComponent(id)}`, {
      method: "DELETE",
    });
    if (selectedId === id) setSelectedId(null);
    await fetchComments();
  };

  const jumpToComment = (c: ReviewComment) => {
    setSelectedId(c.id);
    if (c.context.theme !== getCurrentTheme()) {
      applyTheme(c.context.theme);
      setTheme(c.context.theme);
    }
    const sameWindow = c.context.windowEntry === windowEntry;
    const samePath = c.context.urlPath === routeKey;
    if (!sameWindow || !samePath) {
      sessionStorage.setItem(PENDING_JUMP_KEY, c.id);
      window.location.href = c.context.urlPath;
      return;
    }
    setPulsingId(c.id);
    const el = resolveAnchorElement(c.anchor);
    el?.scrollIntoView({ behavior: "smooth", block: "center" });
    window.setTimeout(() => setPulsingId(null), 3500);
  };

  const switchScenario = async (nextScenario: string) => {
    const res = await fetch("/__review/scenario", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ scenario: nextScenario }),
    });
    if (res.ok) {
      const target = meta.scenarios.find((s) => s.id === nextScenario);
      window.location.href = target?.route || "/today";
    }
  };

  const switchWindow = (entry: string) => {
    if (entry === "dashboard") window.location.href = "/today";
    else if (entry === "onboarding") window.location.href = "/onboarding";
    else if (entry === "pill") window.location.href = "/pill.html";
    else if (entry === "tray-popover")
      window.location.href = "/tray-popover.html";
    else if (entry === "chat-bubble")
      window.location.href = "/chat-bubble.html";
  };

  const switchLocale = (nextLoc: string) => {
    localStorage.setItem("i18nextLng", nextLoc);
    setLocale(nextLoc);
    window.location.reload();
  };

  const switchAuthor = (nextAuthor: string) => {
    localStorage.setItem(AUTHOR_STORAGE_KEY, nextAuthor);
    setAuthor(nextAuthor);
  };

  const pinsForCurrentView = useMemo(
    () =>
      comments.filter(
        (c) =>
          c.context.windowEntry === windowEntry &&
          c.context.urlPath.split("?")[0] === routeKey.split("?")[0] &&
          (filterStatus === "all" || c.status === filterStatus),
      ),
    [comments, filterStatus, routeKey, windowEntry],
  );

  const drawerComments = useMemo(
    () =>
      comments.filter((c) => {
        if (filterStatus !== "all" && c.status !== filterStatus) return false;
        if (filterScope === "route") {
          return (
            c.context.windowEntry === windowEntry &&
            c.context.urlPath.split("?")[0] === routeKey.split("?")[0]
          );
        }
        return true;
      }),
    [comments, filterScope, filterStatus, routeKey, windowEntry],
  );

  const openCount = useMemo(
    () => comments.filter((c) => c.status === "open").length,
    [comments],
  );

  return (
    <>
      {commentMode && (
        <div className="rw-mode-banner">
          <span>
            Modo Comentário ativo — clique num elemento ou arraste uma região
            (modais Radix ficam abertos)
          </span>
          <button
            type="button"
            onClick={() => {
              setCommentMode(false);
              setDraftPin(null);
              setHoverInfo(null);
            }}
          >
            Sair (Esc)
          </button>
        </div>
      )}

      {commentMode && hoverInfo && !dragBox && (
        <div
          className="rw-hover-box"
          style={{
            left: hoverInfo.rect.left,
            top: hoverInfo.rect.top,
            width: hoverInfo.rect.width,
            height: hoverInfo.rect.height,
          }}
        >
          <span className="rw-hover-label">{hoverInfo.label}</span>
        </div>
      )}

      {dragBox && (
        <div
          className="rw-drag-box"
          style={{
            left: dragBox.left,
            top: dragBox.top,
            width: dragBox.width,
            height: dragBox.height,
          }}
        />
      )}

      {/* Rendered pins anchored to live DOM elements */}
      {pinsForCurrentView.map((c) => {
        const pos = resolveAnchorPosition(c.anchor);
        return (
          <div key={c.id}>
            {pos.boxRect && (
              <div
                className={`rw-pin-box ${c.priority === "blocker" ? "blocker" : ""}`}
                style={{
                  left: pos.boxRect.left,
                  top: pos.boxRect.top,
                  width: pos.boxRect.width,
                  height: pos.boxRect.height,
                }}
              />
            )}
            <button
              type="button"
              className={`rw-pin ${c.priority === "blocker" ? "blocker" : ""} ${c.status === "resolved" ? "resolved" : ""} ${pulsingId === c.id ? "pulsing" : ""}`}
              style={{ left: pos.x, top: pos.y }}
              title={`#${c.number} (${c.author}): ${c.body}`}
              onClick={() => {
                setSelectedId(c.id);
                setDrawerOpen(true);
              }}
            >
              {c.number}
            </button>
          </div>
        );
      })}

      {/* Inline Composer Popover */}
      {draftPin && (
        <div
          className="rw-composer"
          style={{ left: draftPin.x, top: draftPin.y }}
        >
          <div className="rw-row-between">
            <span className="rw-composer-meta">
              {draftPin.anchor.reactComponents.slice(0, 2).join(" › ") ||
                draftPin.anchor.selector}
            </span>
            <span className="rw-badge blue">{author}</span>
          </div>
          <textarea
            ref={textareaRef}
            className="rw-textarea"
            placeholder="Descreva o ajuste visual, fluxo UX ou dúvida..."
            value={draftBody}
            onChange={(e) => setDraftBody(e.target.value)}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                void submitNewComment();
              }
            }}
          />
          {draftError && (
            <div
              style={{ fontSize: "11.5px", color: "#DC2626", fontWeight: 600 }}
            >
              {draftError}
            </div>
          )}
          <div className="rw-row-between">
            <div className="rw-row">
              <select
                className="rw-light-select"
                value={draftCategory}
                onChange={(e) =>
                  setDraftCategory(e.target.value as ReviewCategory)
                }
              >
                {Object.entries(CATEGORY_LABELS).map(([k, lbl]) => (
                  <option key={k} value={k}>
                    {lbl}
                  </option>
                ))}
              </select>
              <select
                className="rw-light-select"
                value={draftPriority}
                onChange={(e) =>
                  setDraftPriority(e.target.value as ReviewPriority)
                }
              >
                <option value="normal">Normal</option>
                <option value="blocker">Blocker</option>
              </select>
            </div>
            <div className="rw-row">
              <button
                type="button"
                className="rw-light-btn"
                onClick={() => setDraftPin(null)}
              >
                Cancelar
              </button>
              <button
                type="button"
                className="rw-light-btn primary"
                disabled={saving || !draftBody.trim()}
                onClick={() => void submitNewComment()}
              >
                {saving ? "Salvando..." : "Salvar"}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Comments Drawer */}
      {drawerOpen && (
        <aside className="rw-drawer">
          <div className="rw-drawer-head">
            <div className="rw-row-between">
              <h2 className="rw-drawer-title">
                Comentários ({openCount} abertos)
              </h2>
              <button
                type="button"
                className="rw-light-btn"
                onClick={() => setDrawerOpen(false)}
              >
                Fechar
              </button>
            </div>
            <div className="rw-row">
              <select
                className="rw-light-select"
                value={filterScope}
                onChange={(e) =>
                  setFilterScope(e.target.value as "route" | "all")
                }
              >
                <option value="route">Tela atual ({routeKey})</option>
                <option value="all">Todas as telas ({comments.length})</option>
              </select>
              <select
                className="rw-light-select"
                value={filterStatus}
                onChange={(e) =>
                  setFilterStatus(e.target.value as "open" | "resolved" | "all")
                }
              >
                <option value="open">Abertos</option>
                <option value="resolved">Resolvidos</option>
                <option value="all">Todos</option>
              </select>
            </div>
          </div>

          <div className="rw-drawer-list">
            {drawerComments.length === 0 && (
              <div
                style={{
                  textAlign: "center",
                  padding: "32px 12px",
                  color: "#4E5563",
                  fontSize: "13px",
                }}
              >
                Nenhum comentário neste filtro. Pressione <strong>C</strong>{" "}
                para clicar em qualquer elemento e comentar.
              </div>
            )}
            {drawerComments.map((c) => (
              <div
                key={c.id}
                className={`rw-card ${selectedId === c.id ? "selected" : ""}`}
              >
                <div className="rw-row-between">
                  <button
                    type="button"
                    className="rw-row"
                    style={{
                      border: 0,
                      background: "transparent",
                      padding: 0,
                      cursor: "pointer",
                      color: "inherit",
                      textAlign: "left",
                    }}
                    onClick={() => jumpToComment(c)}
                  >
                    <span
                      className={`rw-badge ${c.priority === "blocker" ? "blocker" : "blue"}`}
                    >
                      #{c.number}
                    </span>
                    <strong style={{ fontSize: "12.5px" }}>{c.author}</strong>
                    <span className="rw-badge">
                      {CATEGORY_LABELS[c.category]}
                    </span>
                    {c.status === "resolved" && (
                      <span className="rw-badge resolved">Resolvido</span>
                    )}
                  </button>
                  <button
                    type="button"
                    style={{
                      border: 0,
                      background: "transparent",
                      padding: 0,
                      cursor: "pointer",
                      fontSize: "10.5px",
                      color: "#1D4ED8",
                      fontFamily: "JetBrains Mono, monospace",
                    }}
                    title="Ir para esta tela e destacar elemento"
                    onClick={() => jumpToComment(c)}
                  >
                    {c.context.urlPath} ↗
                  </button>
                </div>

                <div className="rw-composer-meta">
                  {c.anchor.reactComponents.slice(0, 2).join(" › ") ||
                    c.anchor.selector}
                  {c.anchor.textSnippet ? ` · "${c.anchor.textSnippet}"` : ""}
                </div>

                <div style={{ fontSize: "13.5px", lineHeight: 1.45 }}>
                  {c.body}
                </div>

                {c.replies.length > 0 && (
                  <div
                    style={{
                      display: "flex",
                      flexDirection: "column",
                      gap: "5px",
                    }}
                  >
                    {c.replies.map((r) => (
                      <div key={r.id} className="rw-reply">
                        <strong>{r.author}:</strong> {r.body}
                      </div>
                    ))}
                  </div>
                )}

                <div className="rw-row" style={{ marginTop: "4px" }}>
                  <input
                    style={{
                      flex: 1,
                      height: "28px",
                      padding: "0 8px",
                      borderRadius: "6px",
                      border: "1px solid #CFD5DD",
                      fontSize: "12px",
                    }}
                    placeholder="Responder..."
                    value={replyDrafts[c.id] || ""}
                    onChange={(e) =>
                      setReplyDrafts((prev) => ({
                        ...prev,
                        [c.id]: e.target.value,
                      }))
                    }
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void addReply(c);
                    }}
                  />
                  <button
                    type="button"
                    className="rw-light-btn"
                    onClick={() => void addReply(c)}
                  >
                    Enviar
                  </button>
                </div>

                <div className="rw-row-between">
                  <button
                    type="button"
                    className="rw-light-btn"
                    onClick={() => void toggleStatus(c)}
                  >
                    {c.status === "open" ? "Marcar resolvido" : "Reabrir"}
                  </button>
                  <button
                    type="button"
                    className="rw-light-btn danger"
                    onClick={() => void deleteComment(c.id)}
                  >
                    Excluir
                  </button>
                </div>
              </div>
            ))}
          </div>
        </aside>
      )}

      {/* Floating Compact Review Bar */}
      <div className={`rw-bar ${collapsed ? "collapsed" : ""}`}>
        <span className="rw-brand">
          <span className="rw-coral" />
          Review
        </span>

        {!collapsed && (
          <>
            <select
              className="rw-select"
              title="Alternar janela"
              value={
                routeKey.startsWith("/onboarding") ? "onboarding" : windowEntry
              }
              onChange={(e) => switchWindow(e.target.value)}
            >
              <option value="dashboard">Dashboard</option>
              <option value="onboarding">Onboarding</option>
              <option value="pill">Pill</option>
              <option value="tray-popover">Tray Popover</option>
              <option value="chat-bubble">Ask Bubble</option>
            </select>

            {meta.scenarios.length > 0 && (
              <select
                className="rw-select"
                title="Cenário de dados fictícios"
                value={meta.scenario}
                onChange={(e) => void switchScenario(e.target.value)}
              >
                {meta.scenarios.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.id}
                  </option>
                ))}
              </select>
            )}

            <select
              className="rw-select"
              title="Idioma (i18n)"
              value={locale}
              onChange={(e) => switchLocale(e.target.value)}
            >
              <option value="pt">PT</option>
              <option value="en">EN</option>
              <option value="de">DE</option>
              <option value="es">ES</option>
              <option value="fr">FR</option>
            </select>

            <button
              type="button"
              className="rw-btn"
              onClick={() => {
                const next = theme === "dark" ? "light" : "dark";
                applyTheme(next);
                setTheme(next);
              }}
            >
              {theme === "dark" ? "Dark" : "Light"}
            </button>

            <select
              className="rw-select"
              title="Autor dos comentários"
              value={author}
              onChange={(e) => switchAuthor(e.target.value)}
            >
              <option value="Marcos">Marcos</option>
              <option value="UX Expert">UX Expert</option>
            </select>

            <span className="rw-sep" />

            <button
              type="button"
              className={`rw-btn ${commentMode ? "active" : ""}`}
              onClick={() => {
                setCommentMode((m) => !m);
                setDraftPin(null);
              }}
            >
              {commentMode ? "Comentar ON (C)" : "Comentar (C)"}
            </button>

            <button
              type="button"
              className={`rw-btn ${drawerOpen ? "active" : ""}`}
              onClick={() => setDrawerOpen((d) => !d)}
            >
              Comentários ({openCount})
            </button>

            {windowEntry === "pill" && (
              <button
                type="button"
                className="rw-btn coral"
                onClick={() => {
                  window.__openstyleReviewSim?.emitHotkeyDown("pt");
                  window.setTimeout(
                    () => window.__openstyleReviewSim?.emitAudioLevel(0.65),
                    300,
                  );
                }}
              >
                Simular Pill
              </button>
            )}
          </>
        )}

        <button
          type="button"
          className="rw-btn"
          title={collapsed ? "Expandir barra de revisão" : "Recolher barra"}
          onClick={() => setCollapsed((v) => !v)}
        >
          {collapsed ? `Review (${openCount})` : "×"}
        </button>
      </div>
    </>
  );
}
