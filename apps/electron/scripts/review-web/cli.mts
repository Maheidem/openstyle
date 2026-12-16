import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http, { type IncomingMessage, type ServerResponse } from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createServer as createViteServer } from "vite";
import { startIsolated } from "../../../../scripts/proto/lib/isolated-app.mjs";
import {
  loadSeed,
  SCENARIOS,
} from "../../../../scripts/proto/scenarios/index.mts";
import {
  enforceHttpReviewAuth,
  isAuthorizedRequest,
  REVIEW_TOKEN_PARAM,
} from "./auth.mts";
import {
  type CreateCommentInput,
  type PatchCommentInput,
  ReviewCommentStore,
} from "./store.mts";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const electronDir = path.resolve(__dirname, "../..");
const repoRoot = path.resolve(electronDir, "../..");
const serverStartupJs = path.join(repoRoot, "apps/server/dist/startup.js");
const commentsPath = path.join(repoRoot, ".proto/review-comments.jsonl");

function parseArgs(argv: string[]): {
  lan: boolean;
  port: number;
  scenario: string;
  token: string | null;
} {
  let lan = false;
  let port = 8787;
  let scenario = "review-full";
  let token: string | null = null;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--lan") lan = true;
    else if (a === "--port" && argv[i + 1]) port = Number(argv[++i]);
    else if (a === "--scenario" && argv[i + 1]) scenario = argv[++i];
    else if (a === "--token" && argv[i + 1]) token = argv[++i];
  }
  return { lan, port, scenario, token };
}

function getFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      srv.close(() => {
        if (addr && typeof addr === "object") resolve(addr.port);
        else reject(new Error("Could not allocate free port"));
      });
    });
    srv.on("error", reject);
  });
}

function getLanIps(): string[] {
  const ips: string[] = [];
  const ifaces = os.networkInterfaces();
  for (const entries of Object.values(ifaces)) {
    for (const info of entries || []) {
      if (info.family === "IPv4" && !info.internal) {
        ips.push(info.address);
      }
    }
  }
  return [...new Set(ips)];
}

async function readJsonBody<T>(req: IncomingMessage): Promise<T> {
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
    total += buf.length;
    if (total > 1_048_576) throw new Error("Request body too large");
    chunks.push(buf);
  }
  return JSON.parse(Buffer.concat(chunks).toString("utf8") || "{}") as T;
}

function sendJson(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, {
    "Content-Type": "application/json; charset=utf-8",
    "Cache-Control": "no-store",
  });
  res.end(JSON.stringify(body));
}

function proxyHttpToServer(
  req: IncomingMessage,
  res: ServerResponse,
  targetPort: number,
  serverToken: string,
): void {
  const headers: Record<string, string | string[] | undefined> = {
    ...req.headers,
    host: `127.0.0.1:${targetPort}`,
    authorization: `Bearer ${serverToken}`,
  };
  // Strip LAN Origin so trustedOriginMiddleware accepts the proxied request
  // without weakening apps/server's CORS/origin boundary.
  delete headers.origin;
  delete headers.referer;

  const upstream = http.request(
    {
      hostname: "127.0.0.1",
      port: targetPort,
      path: req.url,
      method: req.method,
      headers,
    },
    (upRes) => {
      res.writeHead(upRes.statusCode || 502, upRes.headers);
      // Stream directly without buffering (preserves Ask streaming `getReader()`).
      upRes.pipe(res);
    },
  );
  upstream.on("error", (err) => {
    if (!res.headersSent) {
      sendJson(res, 502, {
        error: "Upstream server unavailable",
        detail: String(err),
      });
    }
  });
  req.pipe(upstream);
}

function proxyWsStreamToServer(
  req: IncomingMessage,
  clientSocket: net.Socket,
  head: Buffer,
  targetPort: number,
  serverToken: string,
): void {
  const parsed = new URL(req.url || "/stream", "http://127.0.0.1");
  parsed.searchParams.set("token", serverToken);
  const targetPath = `${parsed.pathname}${parsed.search}`;

  const upstream = net.connect(targetPort, "127.0.0.1", () => {
    const lines = [`GET ${targetPath} HTTP/1.1`];
    for (const [k, v] of Object.entries(req.headers)) {
      const lk = k.toLowerCase();
      if (lk === "origin" || lk === "cookie" || lk === "host") continue;
      if (Array.isArray(v)) {
        for (const item of v) lines.push(`${k}: ${item}`);
      } else if (v !== undefined) {
        lines.push(`${k}: ${v}`);
      }
    }
    lines.push(`Host: 127.0.0.1:${targetPort}`);
    lines.push("", "");
    upstream.write(lines.join("\r\n"));
    if (head.length > 0) upstream.write(head);
    upstream.pipe(clientSocket);
    clientSocket.pipe(upstream);
  });

  upstream.on("error", () => clientSocket.destroy());
  clientSocket.on("error", () => upstream.destroy());
}

async function bootIsolatedScenario(scenarioId: string) {
  const seed = await loadSeed(scenarioId);
  if (!seed) {
    throw new Error(
      `Unknown scenario '${scenarioId}'. Available: ${SCENARIOS.map((s) => s.id).join(", ")}`,
    );
  }
  const port = await getFreePort();
  const token = crypto.randomBytes(18).toString("hex");
  const iso = await startIsolated({ port, token, seed });
  // Ensure the meetings feature flag is active on the isolated server.
  await fetch(`${iso.url}/api/config/flags/meetings`, {
    method: "PUT",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({ value: true }),
  }).catch(() => {});
  return { scenario: scenarioId, iso };
}

async function main(): Promise<void> {
  const args = parseArgs(process.argv.slice(2));
  if (!fs.existsSync(serverStartupJs)) {
    console.log("Building @openstyle/server (first run)...");
    execFileSync("pnpm", ["turbo", "build", "--filter=@openstyle/server"], {
      cwd: repoRoot,
      stdio: "inherit",
    });
  }

  const host = args.lan ? "0.0.0.0" : "127.0.0.1";
  const reviewToken = args.lan
    ? args.token || crypto.randomBytes(18).toString("base64url")
    : null;

  const store = new ReviewCommentStore(commentsPath);
  let active = await bootIsolatedScenario(args.scenario);

  const httpServer = http.createServer();
  const vite = await createViteServer({
    configFile: path.join(electronDir, "vite.review.config.ts"),
    server: {
      middlewareMode: true,
      hmr: { server: httpServer },
    },
    appType: "spa",
  });

  // Preserve Vite's HMR upgrade listeners, wrapped behind the review auth gate.
  const viteUpgradeListeners = httpServer.listeners("upgrade").slice();
  httpServer.removeAllListeners("upgrade");

  httpServer.on("upgrade", (req, socket, head) => {
    if (!isAuthorizedRequest(req, reviewToken)) {
      socket.write("HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\n");
      socket.destroy();
      return;
    }
    const pathname = new URL(req.url || "/", "http://127.0.0.1").pathname;
    if (pathname === "/stream" || pathname.startsWith("/api/stream")) {
      proxyWsStreamToServer(
        req,
        socket as net.Socket,
        head,
        active.iso.port,
        active.iso.token,
      );
      return;
    }
    for (const listener of viteUpgradeListeners) {
      (listener as (r: IncomingMessage, s: typeof socket, h: Buffer) => void)(
        req,
        socket,
        head,
      );
    }
  });

  httpServer.on("request", async (req, res) => {
    try {
      if (enforceHttpReviewAuth(req, res, reviewToken)) return;

      const parsed = new URL(req.url || "/", "http://127.0.0.1");
      const pathname = parsed.pathname;

      if (pathname === "/__review/meta" && req.method === "GET") {
        sendJson(res, 200, {
          scenario: active.scenario,
          scenarios: SCENARIOS.map(({ id, description, route }) => ({
            id,
            description,
            route,
          })),
        });
        return;
      }

      if (pathname === "/__review/scenario" && req.method === "POST") {
        const body = await readJsonBody<{ scenario?: string }>(req);
        if (!body.scenario) {
          sendJson(res, 400, { error: "Missing scenario" });
          return;
        }
        const prev = active;
        active = await bootIsolatedScenario(body.scenario);
        prev.iso.stop();
        sendJson(res, 200, { ok: true, scenario: active.scenario });
        return;
      }

      if (pathname === "/__review/comments" && req.method === "GET") {
        sendJson(res, 200, { comments: store.list() });
        return;
      }

      if (pathname === "/__review/comments" && req.method === "POST") {
        const body = await readJsonBody<CreateCommentInput>(req);
        if (!body.body || !body.context || !body.anchor) {
          sendJson(res, 400, { error: "Missing comment fields" });
          return;
        }
        const created = await store.create(body);
        sendJson(res, 201, created);
        return;
      }

      if (pathname.startsWith("/__review/comments/")) {
        const id = decodeURIComponent(
          pathname.slice("/__review/comments/".length),
        );
        if (req.method === "PATCH") {
          const patch = await readJsonBody<PatchCommentInput>(req);
          const updated = await store.patch(id, patch);
          if (!updated) {
            sendJson(res, 404, { error: "Comment not found" });
            return;
          }
          sendJson(res, 200, updated);
          return;
        }
        if (req.method === "DELETE") {
          const ok = await store.remove(id);
          if (!ok) {
            sendJson(res, 404, { error: "Comment not found" });
            return;
          }
          sendJson(res, 200, { ok: true });
          return;
        }
      }

      if (pathname === "/api" || pathname.startsWith("/api/")) {
        proxyHttpToServer(req, res, active.iso.port, active.iso.token);
        return;
      }

      vite.middlewares(req, res, () => {
        res.writeHead(404);
        res.end("Not found");
      });
    } catch (err) {
      if (!res.headersSent) {
        sendJson(res, 500, { error: String(err) });
      }
    }
  });

  const cleanup = async () => {
    active.iso.stop();
    await vite.close().catch(() => {});
    httpServer.close();
    process.exit(0);
  };
  process.on("SIGINT", () => void cleanup());
  process.on("SIGTERM", () => void cleanup());

  await new Promise<void>((resolve) => {
    httpServer.listen(args.port, host, () => resolve());
  });

  console.log("\n=== Openstyle Web Review Harness (Real Renderer) ===");
  console.log(`Scenario:  ${active.scenario}`);
  console.log(`Comments:  ${commentsPath}`);
  if (args.lan && reviewToken) {
    const qs = `?${REVIEW_TOKEN_PARAM}=${encodeURIComponent(reviewToken)}`;
    console.log(`Local:     http://127.0.0.1:${args.port}/${qs}`);
    for (const ip of getLanIps()) {
      console.log(`LAN/VPN:   http://${ip}:${args.port}/${qs}`);
    }
  } else {
    console.log(`Local:     http://127.0.0.1:${args.port}/`);
    console.log("Tip: pass `-- --lan` to expose on LAN with URL token auth.");
  }
  console.log("");
}

void main();
