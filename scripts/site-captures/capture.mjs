// Site captures: real screenshots and a pill video of the Openstyle desktop
// app for the landing page, written to site/assets/screens/.
//
// Run from the repo root:  node scripts/site-captures/capture.mjs
// See README.md. The run is isolated: its own server (127.0.0.1:8790), its
// own fake model server (127.0.0.1:8787), a throwaway profile in a temp dir.
// The only contact with a running installed app is the boot health probe the
// app sends to 127.0.0.1:4649.
import { spawn } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { startFakeModelServer } from "./fake-model-server.mjs";
import { seedDatabase } from "./seed-data.mjs";

// `--only pill` runs just the pill video; `--only dash` just the dashboard
// run; `--only onboarding` just the first-run model step; `--only paused`
// just the paused meeting recording.
const ONLY = process.argv[2] === "--only" ? process.argv[3] : null;

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const ELECTRON_DIR = join(REPO, "apps/electron");
const OUT = join(REPO, "site/assets/screens");
const MAIN_JS = join(ELECTRON_DIR, "out/main/index.js");
const SERVER_JS = join(REPO, "apps/server/dist/startup.js");

const SERVER_PORT = 8790;
const MODEL_PORT = 8787;
const SERVER_URL = `http://127.0.0.1:${SERVER_PORT}`;
const TOKEN = "site-captures-token-0123456789abcdef0123456789abcdef";
const FRESH_INSTALL = ONLY === "onboarding"; // first run: no default models
const PILL_BG = "#18202E"; // video only: webm has no alpha channel

// playwright is a dependency of apps/electron, not of the repo root.
const { _electron: electron } = createRequire(
  join(ELECTRON_DIR, "package.json"),
)("playwright");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const say = (msg) => console.log(`[site-captures] ${msg}`);
const run = (cmd, args) =>
  new Promise((res, rej) => {
    const p = spawn(cmd, args, { stdio: "inherit" });
    p.on("close", (code) =>
      code === 0 ? res() : rej(new Error(`${cmd} exited with ${code}`)),
    );
  });

for (const f of [MAIN_JS, SERVER_JS]) {
  if (!existsSync(f)) {
    console.error(`missing build output: ${f}\nSee README.md for the build.`);
    process.exit(1);
  }
}

const scratch = mkdtempSync(join(tmpdir(), "openstyle-site-captures-"));
const userData = join(scratch, "user-data");
const dbPath = join(userData, "openstyle.db");
mkdirSync(userData, { recursive: true });
mkdirSync(join(scratch, "home"), { recursive: true });
const workerStandIn = join(scratch, "mlx-worker-stand-in");
// An executable that only waits. The app starts the worker when a recording
// begins (pill). An empty, non-executable file made that start fail with
// "Transcription failed" in the pill (3.0.0). The wait ends after 20 s, so no
// orphan stays after the run.
writeFileSync(workerStandIn, "#!/bin/sh\nexec sleep 20\n", { mode: 0o755 });
mkdirSync(OUT, { recursive: true });

// Stub model files in the SCRATCH cache. The app shows a "not downloaded"
// warning for a selected model that is not on disk. A normal install has
// both default models, so an empty weight file in each snapshot folder makes
// the app show no warning. Nothing can run from them. The first-run shot
// keeps an empty cache: a new install has no model yet.
if (!FRESH_INSTALL) {
  for (const hfId of [
    "mlx-community/Qwen3-ASR-0.6B-8bit",
    "mlx-community/gemma-4-E2B-it-qat-4bit",
  ]) {
    const snap = join(
      scratch,
      "hf",
      "hub",
      `models--${hfId.replaceAll("/", "--")}`,
      "snapshots",
      "stub",
    );
    mkdirSync(snap, { recursive: true });
    writeFileSync(join(snap, "model.safetensors"), "");
  }
}

let serverProc = null;
let modelServer = null;
function cleanup() {
  try {
    serverProc?.kill("SIGKILL");
  } catch {}
  try {
    modelServer?.close();
  } catch {}
  rmSync(scratch, { recursive: true, force: true });
}
process.on("exit", cleanup);
for (const sig of ["SIGINT", "SIGTERM"]) {
  process.on(sig, () => process.exit(130));
}
setTimeout(() => {
  console.error("watchdog: 5 minutes passed, aborting");
  process.exit(3);
}, 300000).unref();

async function waitHttp(url, ms = 30000) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    try {
      if ((await fetch(url)).ok) return;
    } catch {}
    await sleep(250);
  }
  throw new Error(`timeout waiting for ${url}`);
}

async function api(path, body) {
  const res = await fetch(`${SERVER_URL}${path}`, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${TOKEN}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`POST ${path} -> ${res.status}`);
  return res.json();
}

async function waitForWindow(app, pred, what, ms = 30000) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    for (const w of app.windows()) {
      try {
        if (pred(w.url())) return w;
      } catch {}
    }
    await sleep(250);
  }
  throw new Error(`timed out waiting for ${what}`);
}
const isPill = (u) => u.includes("pill");
const isDashboard = (u) => u && !u.includes("pill");

async function closeApp(app) {
  const proc = app.process();
  const t = setTimeout(() => proc.kill("SIGKILL"), 10000);
  try {
    await app.close();
  } catch {
    proc.kill("SIGKILL");
  }
  clearTimeout(t);
}

// Synthetic microphone for the pill page: a voice-band tone with a slow
// amplitude wobble, so the bars move. No real microphone is used.
const FAKE_MIC = () => {
  const ctx = new AudioContext();
  void ctx.resume().catch(() => {});
  const dest = ctx.createMediaStreamDestination();
  const osc = ctx.createOscillator();
  osc.frequency.value = 220;
  const gain = ctx.createGain();
  gain.gain.value = 0.5;
  const lfo = ctx.createOscillator();
  lfo.frequency.value = 3.1;
  const lfoGain = ctx.createGain();
  lfoGain.gain.value = 0.32;
  lfo.connect(lfoGain);
  lfoGain.connect(gain.gain);
  osc.connect(gain);
  gain.connect(dest);
  osc.start();
  lfo.start();
  navigator.mediaDevices.getUserMedia = async () => dest.stream;
};

const written = [];
function record(name) {
  written.push({ name, bytes: statSync(join(OUT, name)).size });
  say(`wrote ${name}`);
}

// ---------------------------------------------------------------------------
// Isolated backend
// ---------------------------------------------------------------------------
modelServer = await startFakeModelServer(MODEL_PORT);
serverProc = spawn("node", [SERVER_JS], {
  cwd: ELECTRON_DIR, // the diarizer and resources resolve from here
  stdio: "ignore",
  env: {
    ...process.env,
    OPENSTYLE_DB_PATH: dbPath,
    PORT: String(SERVER_PORT),
    HOST: "127.0.0.1",
    OPENSTYLE_AUTH_TOKEN: TOKEN,
    // A scratch home and model cache: the built-in models show as not
    // downloaded, so no MLX worker starts and the owner's caches stay as
    // they are.
    HOME: join(scratch, "home"),
    HF_HOME: join(scratch, "hf"),
    HUGGINGFACE_HUB_CACHE: join(scratch, "hf", "hub"),
    // The server only checks that the MLX worker file exists. An empty file
    // lets the built-in models show as on a normal Apple silicon Mac (not
    // the Whisper fallback). It cannot run, and no model is on disk.
    OPENSTYLE_MLX_ASR_WORKER: workerStandIn,
  },
});
await waitHttp(`${SERVER_URL}/api/health`);

// The own server stays for the "Your own server" list. The defaults are the
// built-in models of a new install: Qwen3-ASR (voice) and Gemma 4 E2B (LLM).
await api("/api/servers", { url: `http://127.0.0.1:${MODEL_PORT}` });
const defaults = [
  ["local-mlx", "local-mlx/qwen3-0.6b-8bit", "Qwen3 Fast", "voice"],
  ["local-mlx-llm", "local-mlx-llm/gemma-4-e2b-qat-4bit", "Gemma 4 E2B", "llm"],
];
for (const [provider, model_id, model_name, type] of FRESH_INSTALL
  ? []
  : defaults) {
  await api("/api/models/configured", {
    provider,
    model_id,
    model_name,
    type,
    is_default: true,
  });
}
seedDatabase(dbPath);

writeFileSync(
  join(userData, "settings.json"),
  JSON.stringify({
    onboardingComplete: !FRESH_INSTALL,
    serverUrl: SERVER_URL,
    serverToken: TOKEN,
  }),
);
writeFileSync(
  join(userData, "config.freestyle.json"),
  JSON.stringify({ version: 1, flags: { meetings: true } }),
);
say("isolated server, fake model server and demo data ready");

const launchOptions = {
  args: [
    MAIN_JS,
    "--use-fake-device-for-media-stream",
    "--use-fake-ui-for-media-stream",
    "--force-device-scale-factor=2",
  ],
  env: {
    ...process.env,
    NODE_ENV: "development",
    OPENSTYLE_DB_PATH: dbPath,
    OPENSTYLE_USER_DATA: userData,
    OPENSTYLE_E2E: "1",
    // The recorder writes silence and opens no mic, no system audio and no
    // native helper, so no macOS privacy dialog can appear.
    ...(ONLY === "paused" ? { OPENSTYLE_E2E_FAKE_MEETING_CAPTURE: "1" } : {}),
    ELECTRON_DISABLE_SECURITY_WARNINGS: "true",
  },
  timeout: 60000,
};

// Smallest box around the pill capsule: the largest painted element that is
// smaller than the window.
async function pillBox(pill) {
  return pill.evaluate(() => {
    let best = null;
    for (const el of document.querySelectorAll("body *")) {
      const bg = getComputedStyle(el).backgroundColor;
      if (bg === "rgba(0, 0, 0, 0)" || bg === "transparent") continue;
      const r = el.getBoundingClientRect();
      if (r.width < 20 || r.height < 10) continue;
      if (!best || r.width * r.height > best.width * best.height) {
        best = { x: r.x, y: r.y, width: r.width, height: r.height };
      }
    }
    return best;
  });
}

async function startRecording(pill) {
  await pill.evaluate(FAKE_MIC);
  await pill.evaluate(() =>
    window.electron.ipcRenderer.send("e2e:trigger-hotkey-down"),
  );
}

// 1x webp variant that index.html uses next to a 2x PNG.
async function makeWebp(png, webp, w, h) {
  await run("cwebp", [
    "-quiet",
    "-q",
    "82",
    "-resize",
    String(w),
    String(h),
    join(OUT, png),
    "-o",
    join(OUT, webp),
  ]);
  record(webp);
}

// A focused dashboard window on a dark backdrop, 1280x800, as in run 1.
async function prepareDashboard(app, dash) {
  await dash.waitForLoadState("domcontentloaded");
  await app.evaluate(({ BrowserWindow }) => {
    const w = BrowserWindow.getAllWindows().find((x) => {
      const u = x.webContents.getURL();
      return !u.includes("pill") && !u.includes("bar");
    });
    w?.setSize(1280, 800);
  });
  await dash.evaluate(() => localStorage.setItem("theme", "dark"));
  await dash.reload({ waitUntil: "domcontentloaded" });
}
async function shootDashboard(app, dash, name, opts = {}) {
  await dash.bringToFront();
  await app.evaluate(({ BrowserWindow }) => {
    const w = BrowserWindow.getAllWindows().find((x) => {
      const u = x.webContents.getURL();
      return !u.includes("pill") && !u.includes("bar");
    });
    w?.focus();
  });
  await dash.addStyleTag({
    content: "html { background: #0c0d0f !important; }",
  });
  await sleep(900);
  await dash.screenshot({ path: join(OUT, name), ...opts });
  record(name);
}

// ---------------------------------------------------------------------------
// Run 1: dashboard screenshots and the transparent pill still
// ---------------------------------------------------------------------------
if (!ONLY || ONLY === "dash") {
  const app = await electron.launch(launchOptions);
  try {
    const pill = await waitForWindow(app, isPill, "pill window");
    const dash = await waitForWindow(app, isDashboard, "dashboard window");
    await dash.waitForLoadState("domcontentloaded");

    await app.evaluate(({ BrowserWindow }) => {
      const w = BrowserWindow.getAllWindows().find((x) => {
        const u = x.webContents.getURL();
        return !u.includes("pill") && !u.includes("bar");
      });
      w?.setSize(1280, 800);
    });
    await dash.evaluate(() => localStorage.setItem("theme", "dark"));
    await pill.evaluate(() => localStorage.setItem("theme", "dark"));
    await dash.reload({ waitUntil: "domcontentloaded" });

    const shoot = async (name, opts = {}) => {
      // An unfocused window loses its vibrancy and paints flat dark.
      await dash.bringToFront();
      await app.evaluate(({ BrowserWindow }) => {
        const w = BrowserWindow.getAllWindows().find((x) => {
          const u = x.webContents.getURL();
          return !u.includes("pill") && !u.includes("bar");
        });
        w?.focus();
      });
      // The glass surfaces are translucent and the native vibrancy is not in
      // a page capture. Without a backdrop the PNG is half transparent and
      // looks grey. Paint a dark desktop color behind the page instead.
      await dash.addStyleTag({
        content: "html { background: #0c0d0f !important; }",
      });
      await sleep(900);
      await dash.screenshot({ path: join(OUT, name), ...opts });
      record(name);
    };
    const link = (name) =>
      dash.getByRole("link", { name: new RegExp(`^${name}`) }).first();
    const text = (t, opts = {}) =>
      dash.getByText(t, { exact: false, ...opts }).first();

    // Transcriptions. The first history fetch can race the boot, so reload
    // until the seeded rows show.
    await link("Transcriptions").click();
    for (let i = 0; i < 4; i++) {
      await sleep(2500);
      if (await text("login page is slow on Safari").count()) break;
      await dash.reload({ waitUntil: "domcontentloaded" });
    }
    await text("login page is slow on Safari").waitFor({ timeout: 30000 });
    await shoot("transcriptions.png");

    // Meeting: its folder, then the transcript tab and the summary tab.
    await link("Meetings").click();
    // The page opens the newest meeting and expands its folder. Expand the
    // folder only when it is still closed.
    await sleep(2000);
    const expand = dash.getByRole("button", { name: "Expand Product team" });
    if (await expand.count()) await expand.click();
    await text("Weekly product sync").click();
    await text("onboarding, the Safari bug").waitFor({ timeout: 30000 });
    await shoot("meeting.png");
    await dash.getByRole("tab", { name: /summary/i }).click();
    await text("Code freeze is next Monday").waitFor({ timeout: 15000 });
    await shoot("meeting-summary.png");

    // Ask page: seeded multi-turn conversation with inline citations.
    await link("Ask").click();
    await text("Release date & onboarding plan").waitFor({ timeout: 20000 });
    await text("Who owns the Safari login fix?").waitFor({ timeout: 20000 });
    await shoot("ask.png");

    // Models pages (a client-side route; a reload would not render them).
    await dash.evaluate(() => {
      history.pushState({}, "", "/settings/models");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    await text("Qwen3 Fast").waitFor({ timeout: 30000 });
    await sleep(800);
    await dash
      .getByRole("button", { name: /change/i })
      .first()
      .click();
    await text("Built into Openstyle").waitFor({ timeout: 20000 });
    await shoot("models-picker.png");
    // The dialog alone, for the "flexible" section of the site: its box
    // plus 4 px left and right and 2 px top and bottom (680x330 CSS px,
    // 1360x660 at 2x).
    const dialog = await dash.getByRole("dialog").boundingBox();
    await shoot("models-picker-dialog.png", {
      clip: {
        x: dialog.x - 4,
        y: dialog.y - 2,
        width: dialog.width + 8,
        height: dialog.height + 4,
      },
    });
    await text("Built into Openstyle").click();
    await text("Parakeet").waitFor({ timeout: 20000 });
    await shoot("models-builtin.png");
    await dash.getByLabel("Back to simple view").click();
    await sleep(300);
    await text("Your own server").click();
    await dash
      .getByText("whisper-large-v3-turbo", { exact: true })
      .first()
      .waitFor();
    await shoot("models-server.png");

    // Pill recording: the app's own e2e hotkey IPC, synthetic microphone,
    // transparent background, clipped to the capsule.
    await pill.reload({ waitUntil: "domcontentloaded" });
    await sleep(1500);
    await startRecording(pill);
    await sleep(3200);
    const box = await pillBox(pill);
    if (!box) throw new Error("pill capsule not found");
    const pad = 6;
    // Playwright cannot raise the pill to 2x, so ask CDP for a 2x clip with
    // a transparent page background.
    const cdp = await pill.context().newCDPSession(pill);
    await cdp.send("Emulation.setDefaultBackgroundColorOverride", {
      color: { r: 0, g: 0, b: 0, a: 0 },
    });
    const shot = await cdp.send("Page.captureScreenshot", {
      format: "png",
      captureBeyondViewport: false,
      clip: {
        x: Math.max(0, box.x - pad),
        y: Math.max(0, box.y - pad),
        width: box.width + 2 * pad,
        height: box.height + 2 * pad,
        scale: 2,
      },
    });
    writeFileSync(
      join(OUT, "pill-recording.png"),
      Buffer.from(shot.data, "base64"),
    );
    record("pill-recording.png");
  } finally {
    await closeApp(app);
  }
}

// ---------------------------------------------------------------------------
// First run: the "Recommended for your Mac" model step of a new install.
// No default model is saved, the app opens on the Welcome step.
// ---------------------------------------------------------------------------
if (ONLY === "onboarding") {
  const app = await electron.launch(launchOptions);
  try {
    const dash = await waitForWindow(app, isDashboard, "dashboard window");
    await prepareDashboard(app, dash);
    const root = dash.getByTestId("onboarding-root");
    await root.waitFor({ timeout: 30000 });
    await dash.getByTestId("onboarding-start").click();
    await dash.getByRole("button", { name: "Continue" }).click();
    await dash.getByTestId("onboarding-rec-voice").waitFor({ timeout: 30000 });
    await dash
      .getByTestId("onboarding-model-continue")
      .filter({ hasText: /Download/ })
      .waitFor({ timeout: 30000 });
    // The step is a small card in a big window: clip to 660x340 CSS px
    // (1320x680 at 2x) around it.
    await shootDashboard(app, dash, "onboarding-model.png", {
      clip: { x: 310, y: 240, width: 660, height: 340 },
    });
  } finally {
    await closeApp(app);
  }
  await makeWebp("onboarding-model.png", "onboarding-model-660.webp", 660, 340);
}

// ---------------------------------------------------------------------------
// A meeting recording in the paused state. The recorder runs on the E2E fake
// capture (silence, no microphone). The page shows "Paused" and a frozen
// clock.
// ---------------------------------------------------------------------------
if (ONLY === "paused") {
  const app = await electron.launch(launchOptions);
  try {
    const dash = await waitForWindow(app, isDashboard, "dashboard window");
    await prepareDashboard(app, dash);
    // The boot sweep of orphan recordings runs 3 s after the start. A
    // recording that starts before it is marked "interrupted".
    await sleep(6000);
    await dash.getByRole("link", { name: /^Meetings/ }).click();
    await dash.waitForURL(/\/meetings/);
    await dash.getByRole("button", { name: "Start recording" }).first().click();
    const state = dash.getByTestId("meeting-recording-state");
    await state.waitFor({ timeout: 30000 });
    await sleep(4000);
    await dash.getByTestId("meeting-pause-toggle").click();
    await dash.getByText("Paused", { exact: true }).first().waitFor({
      timeout: 15000,
    });
    await dash.getByTestId("meeting-paused-hint").waitFor({ timeout: 15000 });
    // The recording card alone. The rest of the page shows warnings for
    // models that are not on disk in the scratch cache, so it stays out of
    // the shot: clip to 280x190 CSS px (560x380 at 2x).
    await shootDashboard(app, dash, "meeting-paused.png", {
      clip: { x: 240, y: 105, width: 280, height: 190 },
    });
    // Stop the fake recording so the app quits cleanly.
    await dash.getByTestId("meeting-pause-toggle").click();
    await dash.getByRole("button", { name: /stop/i }).first().click();
  } finally {
    await closeApp(app);
  }
  await makeWebp("meeting-paused.png", "meeting-paused-280.webp", 280, 190);
}

// The 1x webp variants that index.html uses next to each 2x PNG, and the
// social card made from the new Transcriptions shot.
if (!ONLY || ONLY === "dash") {
  const WEBP = [
    ["transcriptions.png", "transcriptions-1600.webp", 1600, 1000],
    ["meeting.png", "meeting-1600.webp", 1600, 1000],
    ["meeting-summary.png", "meeting-summary-1600.webp", 1600, 1000],
    ["ask.png", "ask-1600.webp", 1600, 1000],
    ["models-picker-dialog.png", "models-picker-dialog-680.webp", 680, 330],
  ];
  for (const [png, webp, w, h] of WEBP) {
    await run("cwebp", [
      "-quiet",
      "-q",
      "82",
      "-resize",
      String(w),
      String(h),
      join(OUT, png),
      "-o",
      join(OUT, webp),
    ]);
    record(webp);
  }
  await run("node", [join(REPO, "scripts/site-captures/og-image.mjs")]);
}

// ---------------------------------------------------------------------------
// Run 2: pill video (webm has no alpha, so the page gets a solid color)
// ---------------------------------------------------------------------------
if (!ONLY || ONLY === "pill") {
  const app = await electron.launch(launchOptions);
  const framesDir = join(scratch, "pill-frames");
  let frames = null;
  try {
    const pill = await waitForWindow(app, isPill, "pill window");
    await pill.waitForLoadState("domcontentloaded");
    await pill.evaluate(() => localStorage.setItem("theme", "dark"));
    await pill.reload({ waitUntil: "domcontentloaded" });
    await pill.addStyleTag({
      content: `html, body { background: ${PILL_BG} !important; }`,
    });
    await sleep(800);
    await startRecording(pill);
    // recordVideo captures CSS pixels (1x) into a padded canvas, so grab
    // CDP screenshots at 2x (same trick as the transparent pill still)
    // and assemble the webm with ffmpeg.
    const cdp = await pill.context().newCDPSession(pill);
    const view = await pill.evaluate(() => ({
      w: window.innerWidth,
      h: window.innerHeight,
    }));
    mkdirSync(framesDir);
    const clip = { x: 0, y: 0, width: view.w, height: view.h, scale: 2 };
    frames = [];
    const step = 40; // ms per frame: 25 fps target
    const t0 = Date.now();
    for (let i = 0; Date.now() - t0 < 4000; i++) {
      const f0 = Date.now();
      const shot = await cdp.send("Page.captureScreenshot", {
        format: "png",
        captureBeyondViewport: false,
        clip,
      });
      writeFileSync(
        join(framesDir, `frame_${String(i).padStart(4, "0")}.png`),
        Buffer.from(shot.data, "base64"),
      );
      frames.push(f0);
      const elapsed = Date.now() - f0;
      if (elapsed < step) await sleep(step - elapsed);
    }
    await pill.evaluate(() =>
      window.electron.ipcRenderer.send("e2e:trigger-hotkey-up"),
    );
    await sleep(500);
  } finally {
    await closeApp(app);
  }
  if (!frames || frames.length < 10) {
    throw new Error(`only ${frames?.length ?? 0} pill frames captured`);
  }
  // The loop can run slower than 25 fps; use the measured fps.
  const fps = Math.round((frames.length * 1000) / (frames.at(-1) - frames[0]));
  say(`assembling ${frames.length} pill frames at ${fps} fps`);
  await run("ffmpeg", [
    "-v",
    "error",
    "-y",
    "-framerate",
    String(fps),
    "-i",
    join(framesDir, "frame_%04d.png"),
    "-c:v",
    "libvpx-vp9",
    "-crf",
    "32",
    "-b:v",
    "0",
    "-pix_fmt",
    "yuv420p",
    "-an",
    join(OUT, "pill-recording.webm"),
  ]);
  record("pill-recording.webm");

  // Crop the pill out of the full recording and render the poster frame.
  // Box: the pill's bounding box in the 2x recording, found by reading
  // frames as raw RGB (ffmpeg -f rawvideo -pix_fmt rgb24) and taking the
  // bbox of pixels that differ from the scene bg #18202E (x=124 y=88
  // w=391 h=120), plus a 1-2px margin. Re-measure after any capture change.
  const PILL_CROP = { x: 123, y: 86, w: 394, h: 124 };
  await run("ffmpeg", [
    "-v",
    "error",
    "-y",
    "-i",
    join(OUT, "pill-recording.webm"),
    "-vf",
    `crop=${PILL_CROP.w}:${PILL_CROP.h}:${PILL_CROP.x}:${PILL_CROP.y}`,
    "-c:v",
    "libvpx-vp9",
    "-crf",
    "32",
    "-b:v",
    "0",
    "-an",
    join(OUT, "pill-recording-crop.webm"),
  ]);
  record("pill-recording-crop.webm");
  await run("ffmpeg", [
    "-v",
    "error",
    "-y",
    "-ss",
    "1.5",
    "-i",
    join(OUT, "pill-recording-crop.webm"),
    "-frames:v",
    "1",
    join(OUT, "pill-recording-poster.png"),
  ]);
  record("pill-recording-poster.png");
}

console.log(JSON.stringify(written, null, 2));
process.exit(0); // the exit hook cleans up
