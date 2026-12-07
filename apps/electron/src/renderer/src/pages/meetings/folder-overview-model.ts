import type {
  OverviewActionItem,
  OverviewSource,
} from "@openstyle/validations";

// The pure parts of the folder Overview (issue #374,
// specs/folder-project-page.md 3).

/** Sources that the list shows before the "+N" counter. */
export const SOURCES_SHOWN = 2;

/** Timeline rows shown before "Show all". */
export const TIMELINE_PREVIEW_LIMIT = 5;

/** Decisions / questions / action items shown before "Show all". */
export const ITEMS_PREVIEW_LIMIT = 5;

export type OverviewItemsTab = "decisions" | "questions" | "actions";

/** Pick the first non-empty tab in priority order for a folder overview. */
export function defaultItemsTab(
  counts: { decisions: number; questions: number; actions: number },
  showActions: boolean,
): OverviewItemsTab {
  if (counts.decisions > 0) return "decisions";
  if (counts.questions > 0) return "questions";
  if (showActions && counts.actions > 0) return "actions";
  return "decisions";
}

/** Slice any list to a compact preview and report how many entries are hidden. */
export function visibleItems<T>(
  items: readonly T[],
  expanded: boolean,
  limit: number,
): { shown: T[]; hidden: number } {
  const max = expanded ? items.length : limit;
  return {
    shown: items.slice(0, max),
    hidden: Math.max(0, items.length - max),
  };
}

/** The open items first, then the done items. The server order stays. */
export function splitActionItems(items: readonly OverviewActionItem[]): {
  open: OverviewActionItem[];
  done: OverviewActionItem[];
} {
  return {
    open: items.filter((i) => !i.done),
    done: items.filter((i) => i.done),
  };
}

/** The sources to show, and how many are hidden. */
export function visibleSources(
  sources: readonly OverviewSource[],
  expanded: boolean,
): { shown: OverviewSource[]; hidden: number } {
  return visibleItems(sources, expanded, SOURCES_SHOWN);
}
