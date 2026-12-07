import type { FolderOverview } from "@openstyle/validations";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createInstance } from "i18next";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { queryKeys } from "../../lib/query";
import en from "../../locales/en.json";
import { FolderOverviewView } from "./folder-overview";
import type { OverviewItemsTab } from "./folder-overview-model";

const i18n = createInstance();
await i18n.init({ lng: "en", resources: { en: { translation: en } } });
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: i18n.t.bind(i18n), i18n }),
}));

const source = (id: string, title: string) => ({
  meeting_id: id,
  title,
  started_at: 1_700_000_000_000,
});

const base: FolderOverview = {
  folder: { id: "f1", name: "Harbor", description: null, color: null },
  counts: {
    meetings: 2,
    summarized: 2,
    total_duration_ms: 120000,
    first_meeting_at: 1,
    last_meeting_at: 2,
    stage_counts: {
      transcribe: { ready: 0, blocked: 0 },
      summarize: { ready: 0, blocked: 0 },
      enhance: { ready: 0, blocked: 0 },
      title: { ready: 0, blocked: 0 },
    },
  },
  timeline: [
    {
      meeting_id: "m2",
      title: "Beta plan",
      started_at: 2,
      duration_ms: 60000,
      gist: "We plan the beta.",
    },
    {
      meeting_id: "m1",
      title: "Kickoff",
      started_at: 1,
      duration_ms: 60000,
      gist: null,
    },
  ],
  decisions: [
    {
      key: "1111111111111111",
      text: "Use React Native",
      sources: [source("m1", "Kickoff"), source("m2", "Beta plan")],
    },
  ],
  action_items: [
    {
      key: "aaaaaaaaaaaaaaaa",
      text: "Send the pricing sheet",
      owner: "Ana",
      due: "Friday",
      done: false,
      sources: [source("m1", "Kickoff")],
    },
    {
      key: "bbbbbbbbbbbbbbbb",
      text: "Book the demo room",
      owner: null,
      due: null,
      done: true,
      sources: [source("m2", "Beta plan")],
    },
  ],
  open_questions: [
    {
      key: "2222222222222222",
      text: "Which cloud region for hosting?",
      sources: [source("m1", "Kickoff")],
    },
  ],
  people: [{ name: "Ana Reyes", meeting_count: 2 }],
  tags: [],
  last_activity: 2,
  curated: {
    active: false,
    generated_at: null,
    stale: false,
    raw_counts: { decisions: 1, open_questions: 1 },
  },
};

function render(
  overview: FolderOverview,
  opts?: { showActionItems?: boolean; initialTab?: OverviewItemsTab },
) {
  const client = new QueryClient();
  client.setQueryData(queryKeys.meetings.folderOverview("f1"), overview);
  return renderToStaticMarkup(
    createElement(
      QueryClientProvider,
      { client },
      createElement(FolderOverviewView, {
        folderId: "f1",
        onOpen: vi.fn(),
        ...(opts?.showActionItems === undefined
          ? {}
          : { showActionItems: opts.showActionItems }),
        ...(opts?.initialTab ? { initialTab: opts.initialTab } : {}),
      }),
    ),
  );
}

describe("folder overview view", () => {
  it("puts timeline ahead of the compact tabbed card with Clean up and dismiss button", () => {
    const html = render(base);
    expect(html.indexOf('data-testid="overview-timeline"')).toBeLessThan(
      html.indexOf('data-testid="overview-items-card"'),
    );
    expect(html).toContain("We plan the beta.");
    expect(html).toContain("No summary yet");
    expect(html).toContain("Use React Native");
    expect(html).toContain('aria-label="Dismiss decision: Use React Native"');
    expect(html).toContain("From summaries");
    expect(html).toContain('data-testid="overview-curate-btn"');
    expect(html).toContain("Clean up");
    expect(html).toContain("Ana Reyes");
  });

  it("renders open questions tab with resolve button and curated badge when active", () => {
    const html = render(
      {
        ...base,
        curated: {
          active: true,
          generated_at: 100,
          stale: false,
          raw_counts: { decisions: 1, open_questions: 1 },
        },
      },
      { initialTab: "questions" },
    );
    expect(html).toContain("Which cloud region for hosting?");
    expect(html).toContain(
      'aria-label="Mark question as resolved: Which cloud region for hosting?"',
    );
    expect(html).toContain('data-testid="overview-curated-badge"');
    expect(html).not.toContain('data-testid="overview-curate-btn"');
  });

  it("renders open action items tab with hint and hides done items", () => {
    const html = render(base, { initialTab: "actions" });
    expect(html).toContain("Extracted from meeting summaries in this folder.");
    expect(html).toContain("Send the pricing sheet");
    expect(html).toContain("Owner: Ana");
    expect(html).toContain("Due: Friday");
    expect(html).not.toContain("Book the demo room");
    expect(html).toContain("Show done (1)");
  });

  it("hides the open action items tab when disabled", () => {
    const html = render(base, { showActionItems: false });
    expect(html).not.toContain('data-testid="overview-tab-actions"');
    expect(html).not.toContain('data-testid="overview-actions"');
    expect(html).not.toContain("Send the pricing sheet");
    expect(html).toContain("Use React Native");
  });

  it("caps long timelines and decision lists with Show all toggles", () => {
    const manyDecisions = Array.from({ length: 7 }, (_, i) => ({
      key: `${i}`.repeat(16),
      text: `Decision ${i}`,
      sources: [source("m1", "Kickoff")],
    }));
    const manyTimeline = Array.from({ length: 7 }, (_, i) => ({
      meeting_id: `t${i}`,
      title: `Meeting ${i}`,
      started_at: 1000 - i,
      duration_ms: 60000,
      gist: `Gist ${i}`,
    }));
    const html = render({
      ...base,
      timeline: manyTimeline,
      decisions: manyDecisions,
    });
    expect(html).toContain("Meeting 4");
    expect(html).not.toContain("Meeting 5");
    expect(html).toContain("Decision 4");
    expect(html).not.toContain("Decision 5");
    expect(html).toContain("Show all (7)");
  });

  it("shows empty states", () => {
    const html = render({
      ...base,
      counts: { ...base.counts, meetings: 1, summarized: 0 },
      timeline: [],
      decisions: [],
      action_items: [],
      open_questions: [],
      people: [],
      last_activity: null,
    });
    expect(html).toContain("No decisions in the summaries");
    expect(html).toContain("This folder has no meetings.");
    expect(html).toContain("No names found");
    expect(html).toContain("No tags on the meetings");
    expect(html).toContain("has a summary yet");
  });

  it("says that all items are done", () => {
    const html = render(
      {
        ...base,
        action_items: (base.action_items ?? []).map((a) => ({
          ...a,
          done: true,
        })),
      },
      { initialTab: "actions" },
    );
    expect(html).toContain("All action items are done.");
  });
});
