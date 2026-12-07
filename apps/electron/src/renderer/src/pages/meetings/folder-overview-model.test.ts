import type {
  OverviewActionItem,
  OverviewSource,
} from "@openstyle/validations";
import { describe, expect, it } from "vitest";
import {
  defaultItemsTab,
  ITEMS_PREVIEW_LIMIT,
  SOURCES_SHOWN,
  splitActionItems,
  TIMELINE_PREVIEW_LIMIT,
  visibleItems,
  visibleSources,
} from "./folder-overview-model";

const source = (id: string): OverviewSource => ({
  meeting_id: id,
  title: id,
  started_at: 1,
});
const item = (key: string, done: boolean): OverviewActionItem => ({
  key,
  text: key,
  owner: null,
  due: null,
  done,
  sources: [source("m")],
});

describe("splitActionItems", () => {
  it("separates open and done items and keeps the order", () => {
    const { open, done } = splitActionItems([
      item("a", false),
      item("b", true),
      item("c", false),
    ]);
    expect(open.map((i) => i.key)).toEqual(["a", "c"]);
    expect(done.map((i) => i.key)).toEqual(["b"]);
  });

  it("handles an empty list", () => {
    expect(splitActionItems([])).toEqual({ open: [], done: [] });
  });
});

describe("visibleSources & visibleItems", () => {
  const all = ["a", "b", "c", "d"].map(source);
  it("shows the first sources and counts the rest", () => {
    const { shown, hidden } = visibleSources(all, false);
    expect(shown).toHaveLength(SOURCES_SHOWN);
    expect(hidden).toBe(all.length - SOURCES_SHOWN);
  });

  it("shows all sources when expanded", () => {
    expect(visibleSources(all, true)).toEqual({ shown: all, hidden: 0 });
  });

  it("hides none for a short list", () => {
    expect(visibleSources(all.slice(0, 1), false).hidden).toBe(0);
  });

  it("limits timeline and item previews cleanly", () => {
    expect(TIMELINE_PREVIEW_LIMIT).toBe(5);
    expect(ITEMS_PREVIEW_LIMIT).toBe(5);
    const list = [1, 2, 3, 4, 5, 6, 7];
    expect(visibleItems(list, false, ITEMS_PREVIEW_LIMIT)).toEqual({
      shown: [1, 2, 3, 4, 5],
      hidden: 2,
    });
    expect(visibleItems(list, true, ITEMS_PREVIEW_LIMIT)).toEqual({
      shown: list,
      hidden: 0,
    });
  });
});

describe("defaultItemsTab", () => {
  it("picks the first non-empty tab respecting showActions", () => {
    expect(
      defaultItemsTab({ decisions: 2, questions: 3, actions: 4 }, true),
    ).toBe("decisions");
    expect(
      defaultItemsTab({ decisions: 0, questions: 3, actions: 4 }, true),
    ).toBe("questions");
    expect(
      defaultItemsTab({ decisions: 0, questions: 0, actions: 4 }, true),
    ).toBe("actions");
    expect(
      defaultItemsTab({ decisions: 0, questions: 0, actions: 4 }, false),
    ).toBe("decisions");
  });
});
