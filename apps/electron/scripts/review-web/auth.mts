import crypto from "node:crypto";
import type { IncomingMessage, ServerResponse } from "node:http";

export const REVIEW_COOKIE_NAME = "openstyle_review_auth";
export const REVIEW_TOKEN_PARAM = "review_token";

function safeEqual(a: string, b: string): boolean {
  const bufA = Buffer.from(a);
  const bufB = Buffer.from(b);
  if (bufA.length !== bufB.length) return false;
  return crypto.timingSafeEqual(bufA, bufB);
}

export function parseCookies(
  header: string | undefined,
): Record<string, string> {
  const out: Record<string, string> = {};
  if (!header) return out;
  for (const part of header.split(";")) {
    const idx = part.indexOf("=");
    if (idx === -1) continue;
    const k = part.slice(0, idx).trim();
    const v = part.slice(idx + 1).trim();
    if (k) out[k] = decodeURIComponent(v);
  }
  return out;
}

export function extractReviewToken(req: IncomingMessage): {
  token: string | null;
  fromQuery: boolean;
  cleanUrl: string;
} {
  const rawUrl = req.url || "/";
  const parsed = new URL(rawUrl, "http://localhost");
  const queryToken = parsed.searchParams.get(REVIEW_TOKEN_PARAM);
  if (queryToken) {
    parsed.searchParams.delete(REVIEW_TOKEN_PARAM);
    const clean = `${parsed.pathname}${parsed.search}`;
    return { token: queryToken, fromQuery: true, cleanUrl: clean || "/" };
  }
  const headerToken = req.headers["x-review-token"];
  if (typeof headerToken === "string" && headerToken) {
    return { token: headerToken, fromQuery: false, cleanUrl: rawUrl };
  }
  const cookies = parseCookies(req.headers.cookie);
  if (cookies[REVIEW_COOKIE_NAME]) {
    return {
      token: cookies[REVIEW_COOKIE_NAME],
      fromQuery: false,
      cleanUrl: rawUrl,
    };
  }
  return { token: null, fromQuery: false, cleanUrl: rawUrl };
}

export function isAuthorizedRequest(
  req: IncomingMessage,
  expectedToken: string | null,
): boolean {
  if (!expectedToken) return true;
  const { token } = extractReviewToken(req);
  if (!token) return false;
  return safeEqual(token, expectedToken);
}

/**
 * HTTP gate for `--lan` mode.
 * Returns `true` if the request was handled (either 302 cookie bootstrap or 401),
 * or `false` when authorized and ready to proceed.
 */
export function enforceHttpReviewAuth(
  req: IncomingMessage,
  res: ServerResponse,
  expectedToken: string | null,
): boolean {
  if (!expectedToken) return false;
  const { token, fromQuery, cleanUrl } = extractReviewToken(req);
  if (!token || !safeEqual(token, expectedToken)) {
    res.writeHead(401, { "Content-Type": "text/plain; charset=utf-8" });
    res.end(
      `Unauthorized. Open the review URL with ?${REVIEW_TOKEN_PARAM}=<token>.`,
    );
    return true;
  }
  if (fromQuery && req.method === "GET") {
    res.writeHead(302, {
      "Set-Cookie": `${REVIEW_COOKIE_NAME}=${encodeURIComponent(expectedToken)}; HttpOnly; SameSite=Lax; Path=/`,
      Location: cleanUrl,
    });
    res.end();
    return true;
  }
  return false;
}
