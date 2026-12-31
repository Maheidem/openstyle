import assert from "node:assert/strict";
import fs from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import {
  enforceHttpReviewAuth,
  isAuthorizedRequest,
  REVIEW_COOKIE_NAME,
  REVIEW_TOKEN_PARAM,
} from "./auth.mts";
import { ReviewCommentStore } from "./store.mts";

function fakeReq(
  url: string,
  headers: Record<string, string> = {},
  method = "GET",
): IncomingMessage {
  return { url, headers, method } as unknown as IncomingMessage;
}

describe("ReviewCommentStore (append-only JSONL)", () => {
  it("supports create, reply, resolve, reopen, delete and reload from disk", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "openstyle-rw-store-"));
    const file = path.join(dir, "comments.jsonl");
    try {
      const store = new ReviewCommentStore(file);
      const created = await store.create({
        author: "UX Expert",
        category: "visual-ds",
        priority: "blocker",
        body: "Fix progress bar color to Blue Fence",
        context: {
          windowEntry: "dashboard",
          urlPath: "/settings/models",
          scenario: "review-full",
          theme: "light",
          locale: "pt",
          viewport: { width: 1440, height: 900 },
        },
        anchor: {
          selector: '[data-slot="progress"]',
          reactComponents: ["ModelsPage", "Progress"],
          textSnippet: "65%",
          relX: 0.5,
          relY: 0.5,
          fallbackViewport: { x: 400, y: 300 },
        },
      });
      assert.equal(created.number, 1);
      assert.equal(created.status, "open");

      await store.patch(created.id, {
        reply: { author: "Marcos", body: "Agreed, switching to --ring." },
      });
      await store.patch(created.id, { status: "resolved" });

      // Reload from disk to verify append-only replay
      const reloaded = new ReviewCommentStore(file);
      const list = reloaded.list();
      assert.equal(list.length, 1);
      assert.equal(list[0].replies.length, 1);
      assert.equal(list[0].status, "resolved");
      assert.ok(list[0].resolvedAt);

      await reloaded.patch(created.id, { status: "open" });
      const md = reloaded.exportOpenMarkdown();
      assert.match(md, /\[BLOCKER\]/);
      assert.match(md, /ModelsPage > Progress/);

      const removed = await reloaded.remove(created.id);
      assert.equal(removed, true);
      assert.equal(new ReviewCommentStore(file).list().length, 0);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("serializes 20 concurrent creates without losing events or duplicating numbers", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "openstyle-rw-conc-"));
    const file = path.join(dir, "comments.jsonl");
    try {
      const store = new ReviewCommentStore(file);
      const created = await Promise.all(
        Array.from({ length: 20 }, (_, i) =>
          store.create({
            author: i % 2 === 0 ? "Marcos" : "UX Expert",
            category: "ux-flow",
            priority: "normal",
            body: `Comment ${i}`,
            context: {
              windowEntry: "dashboard",
              urlPath: "/meetings",
              scenario: "review-full",
              theme: "dark",
              locale: "en",
              viewport: { width: 1280, height: 800 },
            },
            anchor: {
              selector: "main",
              reactComponents: ["MeetingsPage"],
              textSnippet: "",
              relX: 0.2,
              relY: 0.3,
              fallbackViewport: { x: 100, y: 100 },
            },
          }),
        ),
      );
      const nums = created.map((c) => c.number).sort((a, b) => a - b);
      assert.deepEqual(
        nums,
        Array.from({ length: 20 }, (_, i) => i + 1),
      );
      assert.equal(new ReviewCommentStore(file).list().length, 20);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("Review LAN Auth", () => {
  const secret = "test-secret-token-123456";

  it("allows everything when token is null (loopback mode)", () => {
    assert.equal(isAuthorizedRequest(fakeReq("/today"), null), true);
  });

  it("rejects missing or wrong token in LAN mode", () => {
    assert.equal(isAuthorizedRequest(fakeReq("/today"), secret), false);
    assert.equal(
      isAuthorizedRequest(
        fakeReq(`/today?${REVIEW_TOKEN_PARAM}=wrong`),
        secret,
      ),
      false,
    );
  });

  it("accepts valid query token and bootstraps HttpOnly cookie via 302", () => {
    let statusCode = 0;
    let headers: Record<string, string> = {};
    const res = {
      writeHead(code: number, h: Record<string, string>) {
        statusCode = code;
        headers = h;
      },
      end() {},
    } as unknown as ServerResponse;

    const handled = enforceHttpReviewAuth(
      fakeReq(`/meetings?meeting=m1&${REVIEW_TOKEN_PARAM}=${secret}`),
      res,
      secret,
    );
    assert.equal(handled, true);
    assert.equal(statusCode, 302);
    assert.equal(headers.Location, "/meetings?meeting=m1");
    assert.match(headers["Set-Cookie"], new RegExp(`${REVIEW_COOKIE_NAME}=`));
    assert.match(headers["Set-Cookie"], /HttpOnly/);
  });

  it("accepts valid HttpOnly cookie on subsequent HTTP & WS requests", () => {
    assert.equal(
      isAuthorizedRequest(
        fakeReq("/stream", { cookie: `${REVIEW_COOKIE_NAME}=${secret}` }),
        secret,
      ),
      true,
    );
  });
});
