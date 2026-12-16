import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import {
  rendererSharedAliases,
  rendererSharedDefine,
} from "./renderer-vite-shared";

const electronDir = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(electronDir, "../..");
const reviewWebDir = resolve(electronDir, "src/review-web");

/**
 * Review-only HTML transform:
 * 1. Removes the strict Electron CSP `<meta>` so Vite's `@vitejs/plugin-react`
 *    inline refresh preamble is allowed in browser review mode.
 * 2. Injects `/@review-web/bootstrap.tsx` BEFORE the app's module script on the
 *    4 visual window entries (`index.html`, `pill.html`, `tray-popover.html`,
 *    `chat-bubble.html`), ensuring `window.api` is installed synchronously
 *    before module-load calls (`dashboard.tsx:40,70`, `pill.tsx:18`).
 *    `meeting-capture.html` is intentionally excluded (hidden audio worklet).
 */
function reviewWebHtmlPlugin(): Plugin {
  return {
    name: "openstyle:review-web-html",
    transformIndexHtml: {
      order: "pre",
      handler(html, ctx) {
        if (ctx.filename.endsWith("meeting-capture.html")) return html;
        const withoutCsp = html.replace(
          /<meta\s+http-equiv=["']Content-Security-Policy["'][^>]*>/gi,
          "<!-- CSP stripped in browser review mode only -->",
        );
        return withoutCsp.replace(
          /(<script\s+type="module"\s+src="\/src\/)/i,
          '<script type="module" src="/@review-web/bootstrap.tsx"></script>\n    $1',
        );
      },
    },
  };
}

export default defineConfig({
  root: resolve(electronDir, "src/renderer"),
  base: "/",
  define: rendererSharedDefine,
  resolve: {
    alias: {
      ...rendererSharedAliases,
      "/@review-web": reviewWebDir,
    },
  },
  plugins: [reviewWebHtmlPlugin(), react(), tailwindcss()],
  server: {
    allowedHosts: true,
    fs: {
      allow: [repoRoot],
    },
  },
});
