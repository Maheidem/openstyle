import type { ReviewAnchor } from "./types";

interface ReactFiberNode {
  type?: unknown;
  return?: ReactFiberNode | null;
}

/** Extracts up to 5 meaningful React component names from a DOM element's fiber. */
export function getReactComponentChain(el: Element): string[] {
  const key = Object.keys(el).find((k) => k.startsWith("__reactFiber$"));
  if (!key) return [];
  const names: string[] = [];
  let node = (el as unknown as Record<string, ReactFiberNode | null>)[key];
  let steps = 0;
  while (node && steps < 60 && names.length < 5) {
    steps++;
    const t = node.type;
    let name: string | null = null;
    if (typeof t === "function") {
      name =
        (t as { displayName?: string; name?: string }).displayName ||
        (t as { name?: string }).name ||
        null;
    } else if (typeof t === "object" && t !== null) {
      const obj = t as {
        displayName?: string;
        render?: { displayName?: string; name?: string };
      };
      name =
        obj.displayName || obj.render?.displayName || obj.render?.name || null;
    }
    if (
      name &&
      name.length > 1 &&
      !name.startsWith("_") &&
      !names.includes(name) &&
      ![
        "Primitive",
        "Slot",
        "SlotClone",
        "Provider",
        "Consumer",
        "Context",
      ].includes(name)
    ) {
      names.push(name);
    }
    node = node.return ?? null;
  }
  return names;
}

function cssEscapeSimple(value: string): string {
  return typeof CSS !== "undefined" && typeof CSS.escape === "function"
    ? CSS.escape(value)
    : value.replace(/["\\]/g, "\\$&");
}

/** Builds a resilient CSS selector prioritizing data-testid, id, aria-label, data-slot. */
export function buildStableSelector(el: Element): string {
  const testId = el.getAttribute("data-testid");
  if (testId) return `[data-testid="${cssEscapeSimple(testId)}"]`;
  if (el.id && !el.id.startsWith("radix-")) {
    return `#${cssEscapeSimple(el.id)}`;
  }

  const parts: string[] = [];
  let cur: Element | null = el;
  let depth = 0;
  while (cur && cur !== document.body && depth < 5) {
    const tid = cur.getAttribute("data-testid");
    if (tid) {
      parts.unshift(`[data-testid="${cssEscapeSimple(tid)}"]`);
      break;
    }
    if (cur.id && !cur.id.startsWith("radix-")) {
      parts.unshift(`#${cssEscapeSimple(cur.id)}`);
      break;
    }
    const tag = cur.tagName.toLowerCase();
    const slot = cur.getAttribute("data-slot");
    let part = slot ? `${tag}[data-slot="${cssEscapeSimple(slot)}"]` : tag;
    const parent = cur.parentElement;
    if (parent) {
      const siblings = (Array.from(parent.children) as Element[]).filter(
        (c) => c.tagName === cur?.tagName,
      );
      if (siblings.length > 1) {
        const idx = siblings.indexOf(cur) + 1;
        part += `:nth-of-type(${idx})`;
      }
    }
    parts.unshift(part);
    cur = parent;
    depth++;
  }
  return parts.join(" > ") || "body";
}

export function captureAnchor(
  el: Element,
  clientX: number,
  clientY: number,
  dragRect?: {
    left: number;
    top: number;
    width: number;
    height: number;
  } | null,
): ReviewAnchor {
  const rect = el.getBoundingClientRect();
  const w = Math.max(rect.width, 1);
  const h = Math.max(rect.height, 1);
  const clamp = (n: number) => Math.max(0, Math.min(1, n));
  const rawText = (el.textContent || "").replace(/\s+/g, " ").trim();
  const textSnippet =
    rawText.length > 90 ? `${rawText.slice(0, 87)}...` : rawText;

  return {
    selector: buildStableSelector(el),
    reactComponents: getReactComponentChain(el),
    textSnippet,
    relX: clamp((clientX - rect.left) / w),
    relY: clamp((clientY - rect.top) / h),
    box: dragRect
      ? {
          relX: clamp((dragRect.left - rect.left) / w),
          relY: clamp((dragRect.top - rect.top) / h),
          relW: clamp(dragRect.width / w),
          relH: clamp(dragRect.height / h),
        }
      : null,
    fallbackViewport: { x: Math.round(clientX), y: Math.round(clientY) },
  };
}

export function resolveAnchorElement(anchor: ReviewAnchor): Element | null {
  try {
    return document.querySelector(anchor.selector);
  } catch {
    return null;
  }
}

export function resolveAnchorPosition(anchor: ReviewAnchor): {
  x: number;
  y: number;
  attached: boolean;
  boxRect: { left: number; top: number; width: number; height: number } | null;
} {
  const el = resolveAnchorElement(anchor);
  if (el) {
    const r = el.getBoundingClientRect();
    if (r.width > 0 || r.height > 0) {
      return {
        x: r.left + r.width * anchor.relX,
        y: r.top + r.height * anchor.relY,
        attached: true,
        boxRect: anchor.box
          ? {
              left: r.left + r.width * anchor.box.relX,
              top: r.top + r.height * anchor.box.relY,
              width: Math.max(12, r.width * anchor.box.relW),
              height: Math.max(12, r.height * anchor.box.relH),
            }
          : null,
      };
    }
  }
  return {
    x: anchor.fallbackViewport.x,
    y: anchor.fallbackViewport.y,
    attached: false,
    boxRect: null,
  };
}
