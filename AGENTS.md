<!-- This section is maintained by the coding agent via lore (https://github.com/BYK/loreai) -->
## Long-term Knowledge

For long-term knowledge entries managed by [lore](https://github.com/BYK/loreai) (gotchas, patterns, decisions, architecture), see [`.lore.md`](.lore.md) in the project root.
<!-- End lore-managed section -->

For cross-platform speech & audio engineering knowledge shared with Openstyle Mobile (audio capture, VAD/segmentation, ASR models/runtimes/quantization, speaker diarization & voiceprints, forced alignment & word timestamps, decoder loop/leak guards, LLM cleanup, and real Mac/Android benchmarks), consult and maintain `/Documents/Tecnologia/Engenharia de Audio e Transcricao/INDICE.md` via the `nextcloud` MCP.

## Working rules (read first)

You work for the owner in this repository.
- The owner decides the scope. Do only what he asked in his last message.
- For a feature or a bug: first investigate, read-only. Then reply with what you found (the cause, with file:line), your proposal, and your questions. Then stop and wait for his answer.
- Do not edit any file before he says yes to a proposal.
- Before any step that reaches outside this folder (push, pull request, merge, release) or deletes files, stop and ask him.
- When you are not sure what he wants, ask instead of guessing.
- **Design System & Mandatory High-Fidelity Review (all agents):** Before proposing, prototyping, or changing any visible UI under `apps/electron/src/renderer/` or `site/`, read [`DESIGN.md`](DESIGN.md) and [`.agents/skills/openstyle-design-system/SKILL.md`](.agents/skills/openstyle-design-system/SKILL.md). Visible UI changes require the approval of `openstyle-designsystem-keeper` (blocking gate, see Governance below) via `pnpm review:web -- --lan` (or `pnpm proto`) in Light and Dark themes before marking the PR ready, `pnpm ds:check` must pass, and the PR body must complete `## UI & Design System Verification`.

## Governance of the Style ecosystem (owner directive, 2026-12-31)

These rules are for work through Okto Nexus. There, they replace the approval steps in "Working rules" above.

- **Approval:** a yes from `style-ecosystem-orchestrator` is a yes from the owner for scope, proposals, prototypes, file edits, branches, worktrees, commits, push, PRs, merges, builds, tests, benchmarks, E2E and technical deliveries. Do not ask the owner again for these.
- **Design gate:** each change of UI, UX, tokens, icons, components or visuals needs the approval of `openstyle-designsystem-keeper` before it is ready. This gate blocks. New tokens and components start in `openstyle-design-system`.
- **Deadlocks:** for a technical problem, a doubt or a disagreement, the orchestrator calls `style-ecosystem-ecc-agent`. Give evidence (files, lines, logs, tests) and follow the result.
- **Only the owner approves:** a public release, an install or replacement of the app on his main Mac, a delete of data or repositories that cannot be undone, and a change of secrets or of models on the M3 Mac.

## Architecture

Openstyle is a local-first dictation **and meeting-notes** app — a fork of `freestyle-voice/freestyle` at tag `0.7.1`, developed and tested on macOS/Apple Silicon. `apps/electron` (Electron shell) runs the `apps/server` Hono API server in an **Electron utility process**, not in the main process: main forks `out/main/server-process.js` (built from `apps/electron/src/server-host/entry.ts`, which calls `startServer()` from `@openstyle/server`) with `utilityProcess.fork`, and restarts it after a crash (`apps/electron/src/main/server-host.ts`). Main and the server talk through `process.parentPort` messages. The server listens on loopback port 4649 (the Dev flavor uses its own port), with a random-port fallback when the port is busy. The renderer talks to the server over a typed Hono RPC client for app data; OS-level actions (hotkeys, paste, tray, capture) go through `contextBridge`/`ipcRenderer`. There is no account, no hosted service and no telemetry — the only outbound network calls are to the STT/LLM providers the user configured with their own keys, plus two opt-in calls: the MLflow export of Enhance and Summarize runs, which stays off unless both `OPENSTYLE_MLFLOW_TRACKING_URI` and `OPENSTYLE_MLFLOW_EXPERIMENT_ID` are set, and one `HEAD` probe of the model endpoint before a cloud run resumes (no key, no meeting data).

**Monorepo** (pnpm workspace `apps/*`, `packages/*`; Turborepo task runner, no Nx; npm scope `@openstyle/*` — `@freestyle-voice/*` is dead):
- `apps/electron` (`@openstyle/electron`) — Electron main + renderer, embeds the server.
- `apps/server` (`@openstyle/server`) — Hono API server (dictation, meetings, models, settings); also independently buildable as a standalone Node entrypoint (`apps/server/src/startup.ts`). The desktop app spawns it.
- `apps/mac` — the native Mac app in Swift and Rust (`specs/native-mac-migration.md`). Phase 1: main window, Voice Pill, tray panel, dictation by hotkey with all providers, live or as a file, and the pages for models, keys, cleanup, settings and the first run; not shipped, and not part of the pnpm workspace. Rust workspace (`crates/`, `core-ffi/`), XcodeGen app (`app/`), UniFFI bridge in `app/Sources/Generated/` (made by `scripts/core`, kept in git). It never opens the data of the released app: `--data <folder>` is mandatory and its bundle id is `com.openstyle.app.native-dev`. The dictation engine is in `crates/openstyle-providers` (speech, live connections, text rules, cleanup, presets, model downloads) and `crates/openstyle-core` (`dictate`). Its tests and those of `crates/openstyle-db` run the code of `apps/server` with node on fictional data (`tools/electron-db`) and compare the results, so they need `pnpm install`. The meetings are in `crates/openstyle-meetings` (rules, prompts and formats) and `openstyle-providers` (`gateway`, `structured`, `profile`: the calls to language models). A change of a dictation or meeting rule, of the LLM gateway, a prompt, a model catalog or `SCHEMA_VERSION` in the server needs the same change here: run `node apps/mac/tools/electron-db/export.mjs` for the generated files, and change the Rust rule for the rest. `apps/mac/tools/eval-cli` puts the Rust core in the place of the server for `pnpm meeting:eval` (skill `meeting-eval`). The hotkey rules (`crates/openstyle-core/src/keys.rs`) are those of `apps/electron/src/main/key-listener.ts`, and the app compiles four helpers from `apps/electron/native`. All that touches the Mac goes through `app/Sources/System/Devices.swift`: a hosted test gives its own functions, so no test opens the microphone, presses a key, uses the clipboard of the person or shows a macOS question. `TEST_RUNNER_OPENSTYLE_EVIDENCE=<folder> scripts/screens` also writes a light and a dark picture of each screen. A test that changes a model after `dictate()` first waits for `atWork()`, and one that writes with `/usr/bin/sqlite3` needs `PRAGMA trusted_schema = ON`: the CI has a slower Mac with macOS 15 and Swift 6.2 (`let x = f { x }` does not compile there). CI: job `native-mac` in `build.yml`; `ADHOC=1` signs as CI does. A program that a hosted test starts must be in the test bundle: from `~/Documents`, macOS asks for a folder permission and blocks the test.
- `packages/stt` — provider-agnostic STT + text/cleanup utilities on the Vercel AI SDK; used only by `apps/server`.
- `packages/utils` — shared utils incl. the logger (`src/logger.ts`).
- `packages/validations` — shared Zod schemas; gives the Hono RPC client type safety with no codegen.
- `packages/sdk` — small shared package. It exports only `OutputMode` (`apps/electron/src/main/ipc/core-ipc.ts`), `parseAppContext`, `AppContextPayload` and the `AppContext` type (`apps/server/src/lib/streaming/transcribe-bias.ts`, `lib/editor/app-context.ts`). The plugin contract (`Plugin`, hooks, registry, loader) is deleted. Do not delete the package without relocating those exports.
- `plugins/`, `templates/`, `packages/create-openstyle-plugin` and the `build-plugins` CI job are deleted.

**Dictation pipeline** (hotkey → delivered text):
1. Native per-platform binary (`apps/electron/native/{macos,windows,linux}-key-listener.*`, spawned by `apps/electron/src/main/key-listener.ts`) emits key-down/up → IPC to the pill (`apps/electron/src/renderer/src/pages/app.tsx`, its own `pill.html` renderer entry). (`native/` also holds the other TypeScript-spawned helpers: `macos-media-control.swift` + `{macos,windows}-output-volume.*` to pause-or-duck audio around dictation (`src/main/audio-control/`, IPC `audio:prepare`/`audio:restore`) and `macos-calendar.swift` for the opt-in EventKit calendar read (`src/main/calendar.ts`, `specs/calendar-eventkit.md`: links a meeting to the running event, attendee names feed speaker naming); fast-paste, system-audio and `fluidaudio-diarize` are covered below. The always-on `{macos,windows}-mic-listener.*` and `src/main/mic-listener.ts` were removed in the lean-wins bundle (`2b9c048`, UX-12 in `specs/lean-audit-2026-09.md` — no renderer ever consumed mic-in-use awareness); the native sources are deleted too.)
2. **Optional per-language hotkeys** (`specs/dictation-language-hotkeys.md`, `language_hotkeys` setting): each configured language can bind a second hotkey that runs the identical flow but pins that one language for the whole recording — via the WS `start` message's `language` field (`languageOverride` in `apps/server/src/routes/stream.ts`) or the `x-dictation-language` header on the batch path (`routes/transcribe.ts`), both funnelled through `resolveLanguageOverride()` (`apps/server/src/lib/language.ts`) so the membership guard can't be bypassed. Pinning also fixes the cleanup prompt's language block, killing the `languages[0]` translate-drift bug class. The default hotkey's behaviour is untouched.
2a. **Ask bubble hotkey** (`specs/meeting-chat-agent.md` 11.6, decision D19; setting `chat_hotkey`, default `Control+Alt+K` on macOS, only while `meeting_chat_enabled` is on): `apps/electron/src/main/hotkeys/chat.ts` runs one more native key listener, like a language hotkey. The key opens the floating bubble (`main/windows/chat-bubble-window.ts`, entry `chat-bubble.html`) with the scope of the Meetings selection (the Meetings page sends it over IPC `chat:selection`), else scope A. The dictation hotkey `Control+Alt` is a prefix of it, so `hotkeys/chat-guard.ts` makes a dictation start wait 150 ms while the chat hotkey is on: K inside the window opens the bubble and starts no dictation. `handleDictationHotkeyDown` goes through the guard; keep that path when you change the start logic.
2b. **Ask research mode** (`specs/meeting-chat-agent.md` 11.9, decision D21; setting `chat_research`, on by default): one Ask turn is one LangGraph.js graph (`apps/server/src/lib/chat/research/graph.ts`, nodes `scope`, `plan`, `act`, `observe`, `reflect`, `blocks`, `synthesize`, `cite_check`, `not_found`). The nodes call the stage methods of `Turn` (`lib/chat/turn.ts`), which hold the code of the old `runChatTurn`; `pipeline.ts` only starts the graph (`research/run.ts`, LangGraph loads by dynamic `import()` after the tracing variables are removed). `trigger.ts` decides by code which question digs (a digging word, or a reason follow-up after a list); a single fact stays on the fast path. In research mode code seeds the leads, builds every tool call from a closed strategy list (`research.ts`) and owns every stop rule (`stopRule`: call cap, no lead, `MAX_ITER` 4 local and 6 cloud, soft deadline, stalled, no repeat). The model only picks `next` from a closed list and a search text of at most 120 characters (`chatReflect`). `cite_check` is the last node: no edge skips it (`tests/chat-graph.test.ts`). The answer trace holds `research` (the trail line is built by the renderer from its fields); step text streams from `config.writer` into the progress poll. Checkpoints (`NodeSqliteSaver`, thread id = the chat run id) are deleted when the turn succeeds and stay when it fails. Eval: `pnpm chat-eval p1 --only dig` (skill `chat-eval`).
3. On WS connect to `GET /api/stream` (`apps/server/src/routes/stream.ts`), the server sends `{sessionTransport}` from `supportsSessionTransport()` (`apps/server/src/lib/streaming/registry.ts`); the renderer latches this once per recording, never re-reading it mid-recording.
4. Capture: streaming-capable providers (`apps/server/src/lib/streaming/providers/*`) push PCM over the WS via `apps/electron/src/renderer/src/lib/streamer.ts` (hotkey-up sends `commit`); everyone else (whisper-local) records a 16kHz WAV via `apps/electron/src/renderer/src/lib/recorder.ts`, POSTed to `POST /api/transcribe` on hotkey-up behind a client-side 360 s abort bound (`AbortSignal.timeout` — never lower: a legitimate long local dictation beats a false failure); while transcribing, the pill's status slot names a cold local model ("Warming up local model…", latched per recording from pre-warm's `cold` flag and shown only after 3 s — never a `PillNotice`, those are reserved for failures).
5. `getProvider()` resolves a `TranscriptionProvider` (`apps/server/src/lib/streaming/{registry,types}.ts`) — cloud via `packages/stt/src/transcribe.ts`, local via `apps/server/src/lib/whisper/server.ts` / `apps/server/src/lib/mlx-asr/server.ts` (a spawned child process: HTTP for whisper, JSON over stdin/stdout for MLX) — with the vocabulary-bias prompt from `apps/server/src/lib/vocabulary-bias.ts`.
6. `apps/server/src/lib/post-process.ts` calls the user's configured LLM (task-resolved, see "LLM task profiles"); the result is saved to `transcription_history`. `stripVocabLeak()` (`packages/stt/src/text.ts`) runs on the raw text on **both** the batch and streaming paths: the vocabulary-bias prompt is sent as the ASR `prompt`/`context` on every chunk and weak audio makes models recite it back as fake speech.
7. Delivery: the renderer calls `window.api.pasteText()` (IPC) → `apps/electron/src/main/paste.ts` (sets clipboard, spawns the native `*-fast-paste` binary to simulate the keystroke). **There is no `POST /api/output/deliver` any more** — `apps/server/src/routes/output.ts` was deleted with the plugin system; delivery is renderer → IPC, nothing server-side.

**Import** (merged in PR #9, on top of 2.4.0): transcribe an existing audio/video file instead of live capture, through the same pipeline. The Import screen (`apps/electron/src/renderer/src/pages/import.tsx` — drop zone, native picker via `window.api.pickImportFile`/`importAudioFile`, a pre-upload weight expectation, then the meetings-style progress card with elapsed time and a client-side Cancel (`job:abort` → `main/abortable-jobs.ts` severs main's fetch — aborting is client-only, server-side work runs on) plus a completion notification; e2e: `apps/electron/tests/import-screen.test.ts`) hands the file path to `apps/electron/src/main/import-audio.ts`, which streams it from disk (`openAsBlob` → `FormData`) and does the multipart `POST /api/transcribe/file` (`apps/server/src/routes/transcribe-file.ts`, mounted as a sibling of `routes/transcribe.ts` — not a fork). The route bounds the upload while **streaming** — a `content-length` pre-check plus a bounded streaming multipart parser (`lib/audio/multipart-stream.ts`) that replaced `hono/body-limit` (whose chunked path itself buffered the whole body) and enforces `MAX_IMPORT_BYTES` (1 GiB) mid-body with a byte-identical 413 — plus an extension allowlist, decodes anything that isn't already a canonical 16 kHz mono PCM16 WAV via the bundled ffmpeg **file→file** (`apps/server/src/lib/audio/decode.ts`, header helpers in `lib/audio/wav.ts`), then runs `runTranscriptionPipeline()` (`apps/server/src/lib/transcription-pipeline.ts`, extracted verbatim from the batch route) — same provider/model/language resolution, vocabulary bias + leak guard, LLM cleanup and `transcription_history` row as dictation. Peak allocation ≈ one decoded WAV (the pipeline's single `readFile`), not the old 2–3× upload (`specs/import-streaming.md`, follow-up card `19fcec19` closed); the dictation lease is still held across decode + STT. Every temp artifact lives in a per-request tmp dir removed on all paths. That bundled LGPL ffmpeg (`apps/electron/scripts/download-ffmpeg.mjs`) is a hard runtime dependency of Import — the reason the `download:ffmpeg` command exists for local dev; `build:*` runs it automatically.

**Meeting import** (`specs/meeting-import.md`): `POST /api/meetings/import` (`apps/server/src/routes/meetings-import.ts`, a sibling router mounted at the same `/meetings` prefix — no `/:id` ordering hazard) turns an existing audio file into a full meeting record instead of a dictation: multipart upload (`audio` + `id` + `audio_dir`, optional `title`/`started_at`) bounded by the same `MAX_IMPORT_BYTES`/extension allowlist now shared via `apps/server/src/lib/audio/import-limits.ts` (extracted from `transcribe-file.ts`), ffmpeg decode to 16 kHz mono WAV **file→file**, then a single `recorded`-status `meetings` row and a `system.wav`-only directory under `<userData>/meetings/<id>` (the WAV is placed by rename from the temp dir — the audio is never held in memory; `specs/import-streaming.md`) — **no `mic.wav`, no `sync.json`**; the pipeline already tolerates both absences. Writing to the *system* channel is deliberate: the diarizer only reads it, so imported recordings get `Them 1..N` labels the naming UI can rename. A 409 guard (existing row id, or a non-empty target dir — the load-bearing protection for a live recording's folder) fires before any decode; there is **no** dictation-activity lease (nothing STT-shaped happens server-side). The 201 response is constructed in the exact `GET /:id` shape so the renderer needs no second fetch. Renderer: drop zone on the meetings empty state plus an Import button in the master-detail rail (`apps/electron/src/renderer/src/pages/meetings/import.tsx`, `useMeetingImport` — click→picker and drag-drop both supported, one import in flight at a time), main IPC `meeting-import:pick-file`/`meeting-import:transcribe` in `apps/electron/src/main/meeting-import.ts` (computes `audio_dir` with the same root as `meeting-recorder.ts`, `started_at` from file mtime so back-catalog lands at its recorded date); on success it selects the new meeting and auto-fires the existing `POST /:id/transcribe` job (409 → noop). Imported meetings get the full pipeline — transcribe/diarize/speakers/summarize/enhance/retry/reveal/delete/retention — identical to recorded ones. Server tests: `apps/server/tests/meetings-import-route.test.ts`; e2e: `apps/electron/tests/meeting-import.test.ts`.

**Meeting Mode** (`specs/meeting-mode.md` → `-diarization.md` → `-transcription-quality.md` → `-speaker-naming.md`; read in that order). Records a meeting as **two channels that are never mixed**: *Me* = the microphone, captured by a hidden `BrowserWindow` running `apps/electron/src/renderer/meeting-capture.html` / `src/renderer/src/meeting-capture.ts` (getUserMedia → AudioWorklet → 16 kHz mono PCM16 over IPC `meeting:mic-chunk`); *Them* = system audio, captured by the native `native/macos-system-audio.swift` Core Audio process tap, spawned and supervised by `src/main/system-audio-capture.ts` (raw PCM on stdout, JSON handshake on stderr). `src/main/meeting-recorder.ts` owns the session and writes `<userData>/meetings/<id>/{mic.wav,system.wav,sync.json}`, enforces the `meeting_max_duration_hours` ceiling, and on relaunch sweeps crash leftovers (`GET /orphans`, filtered against jobs still alive in this process): a `recording` row is finalized `interrupted`, a `transcribing` row lands `failed` with its partial transcript kept. Channel separation *is* the attribution strategy — model-based speaker ID is an optional later pass.

The processing pipeline is server-side, in `apps/server/src/lib/meetings/` (HTTP surface: `apps/server/src/routes/meetings.ts`): `segmenter.ts` (energy-gate split of each channel into bounded chunks so one bad chunk can't lose the meeting) → `transcriber.ts` (same provider resolution and vocabulary bias as dictation; yields the single local whisper server to in-flight dictations via `lib/dictation-activity.ts`) → `merge.ts` (pure: clock-drift correction, whisper silence-hallucination + stuck-loop filters, mic/system echo dedup, timestamp interleave) → `diarize.ts` (optional FluidAudio pass, **system channel only**, writes `speaker_label`) → `speaker-names.ts` (post-merge pass resolving per-meeting names/merges; `meeting_speakers`) → `workflow/` (LLM passes as a LangGraph run: `workflow/runner.ts` starts, chains, resumes and cancels a run, and `workflow/nodes/` holds the steps, for example `identify-speakers.ts`, `correct-chunk.ts` and `summarize.ts`; Enhance writes `enhanced_text`, a separate column, so raw ASR text is never destroyed). `POST /:id/enhance`, `POST /:id/summarize` and the auto-run answer `202` and start a run; the run record in the `llm_runs` tables holds the outcome, so the renderer polls `GET /:id/llm-runs?latest=1` and resumes with `POST /:id/runs/:runId/resume`. The LLM layer under `apps/server/src/lib/llm/` is domain-agnostic (gateway with typed errors and the param ledger, `callUnit` as the one retry layer, the run and call recorder, the `node:sqlite` checkpoint saver, opt-in tracing); meetings are its first user. Every call is recorded, and the LLM inspector in advanced mode shows it (`specs/meeting-enhance-agentic.md`). `language.ts` resolves the transcription language **once per meeting** and persists it to `meetings.language` (a multi-language `languages[0]` pin otherwise silently translates secondary languages). `retention.ts` deletes only the WAVs after `meeting_retention_days` and nulls `audio_dir` as the "audio is gone" marker; DB rows persist. Failure posture across all of this is fail-closed: any stage error degrades silently to the previous behaviour, never a dead meeting. Transcribe jobs are cancellable: `POST /:id/cancel-transcribe` sets a per-meeting flag polled between chunk tasks (in-flight chunks finish and persist, the row lands `failed` — "Cancelled by user" — with every written segment surviving; `retry-failed` claims the same job slot (`lib/meetings/job-registry.ts`) as `/transcribe`/`/diarize`, closing the double-run race, and is cancellable the same way).

Diarization runs the `fluidaudio-diarize` helper — a SwiftPM package at `apps/electron/native/fluidaudio-diarize/`, built by `scripts/compile-native.js` to `resources/bin/darwin-arm64/`, with its ~22 MB `.mlmodelc` set **pre-bundled** under `resources/models/speaker-diarization` (macOS `extraResources`), not downloaded. Both binary and model lookups are deliberate *candidate lists* (`resourcesPath` then `cwd/resources`), not a `resourcesPath ? packaged : dev` branch — that shape is what made dev-mode diarization silently take the packaged branch (fixed in `de9928e`). Don't "simplify" it back.

**LLM task profiles & parameter presets** (`specs/llm-task-profiles.md`): every LLM call site declares one of three task ids (`LLM_TASK_IDS` in `packages/validations/src/llm-task-profiles.ts`) — `cleanup`, `meetingSummarize`, `meetingEnhance` — and gets that task's code-defined defaults (reasoning on/off, temperature, output budget as a number or `"auto"` to keep the call site's own heuristic, timeout) from `apps/server/src/lib/llm/task-profiles.ts`. User-defined parameter presets are named raw-JSON blobs in settings, assignable per task, passed **verbatim** to OpenAI-compatible endpoints (the `server` provider: servers the user runs, stored in `own_servers`, `specs/model-picker-groups.md`) and as a mapped safe subset (minus `LLM_PRESET_DENYLIST_KEYS`) to cloud/native-SDK providers. Resolution runs fresh on every call via `resolveTaskCall()`; the old global `cleanup_sampling` blob still exists but only as a read-time fallback for legacy rows.

**Auto-update**: Builds before 2.15.1 were ad-hoc signed, and Squirrel.Mac rejected their updates *after* downloading them. Since 2.15.1, CI signs the macOS build with the self-signed certificate "Openstyle Release" (not notarized) when the secret `MAC_RELEASE_CERT_P12` is set; with the secret empty, the build stays ad-hoc signed. No test of Squirrel.Mac with that certificate is on record (unverified), so the self-updater stays. `apps/electron/src/main/updater.ts` keeps `electron-updater` only to *check* the feed (`autoDownload` is always false) and installs through `src/main/self-updater.ts` / `self-updater-core.ts` (download → sha verify → unzip → bundle swap → relaunch, manifest at `github.com/Maheidem/openstyle/releases/latest/download/latest-mac.yml`). Other platforms keep the stock electron-updater install path. Consequence for users: updates from 2.15.1 onward keep the permission (TCC) grants (proven 2026-10-13, 2.15.1 to 2.15.2). The update from 2.15.0 or older asks once. Developer ID signing and notarization are open work (#54). The first install still shows a Gatekeeper warning (#58).

**IPC, two tiers, not one convention**:
1. `apps/electron/src/preload/index.ts` → `window.api` (`contextBridge`): OS-level only (paste, hotkeys, tray, permissions, updater, meeting capture/recorder), hand-written per-channel, no schema framework.
2. App data (settings/models/history/vocabulary/meetings/transcribe) over HTTP via `hc<AppType>()` (`apps/electron/src/renderer/src/lib/api.ts`), `AppType` exported from `apps/server/src/index.ts` — the main process uses the same pattern (`serverClient()` in `src/main/server-target.ts`) to read server-owned data before the renderer exists. `apiFetch()` is documented as reserved for what the typed client can't express (binary WAV bodies, fire-and-forget beacons) and merges auth headers additively — never clobber a caller-set header; prefer `getClient()` in new code.
3. A third tier (`window.openstyle`, `apps/electron/src/preload/plugin-bridge.ts`) existed for plugin UI; it was deleted with the plugin system. Nothing injects a narrowed bridge into a `WebContentsView` any more.

Both tiers sit behind the same trust boundary server-side: `trustedOriginMiddleware` + a CORS allowlist (`apps/server/src/lib/trusted-origin.ts`, `app://` or loopback dev origins only) and always-on bearer auth (`apps/server/src/lib/auth.ts`).

**Persistence**: single SQLite file `<userData>/freestyle.db` via Node's built-in `node:sqlite` (`apps/server/src/lib/db.ts`), no ORM. `apps/server/src/lib/schema.ts`: `SCHEMA_VERSION` (45 on 2026-10-21; read `schema.ts` for the current value); migrations run once inside one transaction when `currentVersion < SCHEMA_VERSION` — upstream's 0.8.x line stamped 26, so a fork-only migration numbered below that would be silently skipped for anyone arriving with an upstream-stamped DB; keep `SCHEMA_VERSION` above the highest upstream stamp. Meeting tables (`meetings`, `meeting_segments`, `meeting_summaries`, `meeting_speakers`), the scope-generic LLM call record (`llm_runs`, `llm_run_steps`, `llm_calls`, `llm_call_links`, `llm_checkpoints`, `llm_checkpoint_writes`; only `llm_runs.meeting_id` cascades from `meetings`) plus `transcription_history`, `dictionary`, `vocabulary`, `settings`, `api_keys`. Settings are a flat key-value table (keys in `packages/validations/src/settings-keys.ts`, re-exported by `apps/electron/src/shared/settings-keys.ts`; Zod-validated per-key by `packages/validations`); API keys live in a separate `api_keys` table and are redacted on read.

**Local model management**: two child processes, neither in-process. whisper.cpp is an HTTP server on a loopback port; the MLX worker reads JSON from stdin and writes JSON to stdout. whisper.cpp — models/binaries cached at `~/.cache/freestyle/whisper-{models,bin}` (`MODEL_CACHE_DIR_NAME = "freestyle"` in `apps/server/src/lib/model-cache.ts`; the path still says "freestyle" post-rename, deliberately, to avoid re-downloading multi-GB files); managed by `apps/server/src/lib/whisper/{models,server}.ts`. MLX ASR worker (Apple Silicon only) — PyInstaller binary built from `scripts/mlx_asr_server.py`, downloaded per-release from GitHub Releases and sha256-verified, managed by `apps/server/src/lib/mlx-asr/{runtime,server}.ts`.

**Plugin system: removed** — commit `6211514` (`refactor(electron)!`, v2.0.0) deleted it end to end: main-process plugin host, `plugin-bridge`, renderer plugin pages/API, server plugin routes, and the plugin stage of the pipeline. There are **no `beforeTranscribe`/`afterTranscribe`/`beforeCleanup`/`afterCleanup`/`beforeOutput` hooks anywhere** — that logic now lives inline in `routes/transcribe.ts`, `routes/stream.ts`, and `lib/post-process.ts`. `packages/sdk` keeps only the small shared exports in the monorepo list. `plugins/`, `templates/` and `packages/create-openstyle-plugin` are deleted. README's false plugin claims were corrected in `76201ac` (T1-8) — nothing advertises the plugin system any more.

## Development commands

Toolchain: pnpm 10+ (pinned `10.32.1` via root `packageManager`), Node 22+. Install with `pnpm install`.

| Purpose | Command |
|---|---|
| Run app (dev) | `pnpm dev` |
| Build all packages (generic) | `pnpm build` |
| Build macOS app (.dmg/.zip) | `pnpm --filter @openstyle/electron build:mac` |
| Build Windows app (NSIS .exe) | `pnpm --filter @openstyle/electron build:win` |
| Build Linux app (AppImage/deb) | `pnpm --filter @openstyle/electron build:linux` |
| Test the native Mac app (Rust) | `cd apps/mac && cargo nextest run --workspace` |
| Test the native Mac app (Swift, hosted) | `apps/mac/scripts/screens` |
| Check the native Mac app against the design system | `apps/mac/scripts/design` |
| Build the native Mac app | `apps/mac/scripts/build [Debug\|Release]` |
| Compile native helper binaries only | `pnpm --filter @openstyle/electron compile:native` |
| Fetch/build the bundled ffmpeg (run once for local dev; Import needs it, `build:*` runs it automatically) | `pnpm --filter @openstyle/electron download:ffmpeg` |
| Lint | `pnpm biome check .` |
| Format | `pnpm format` |
| Unused files/deps/exports check | `pnpm run knip` |
| Typecheck (CI-matching, safe on a fresh clone) | `pnpm turbo build --filter=@openstyle/server && pnpm --filter @openstyle/electron typecheck:web && pnpm --filter @openstyle/electron typecheck:tests` |
| Typecheck (full: main+preload, renderer and tests) | `pnpm --filter @openstyle/electron typecheck` |
| Run all tests | `pnpm test` |
| Run server tests | `pnpm --filter @openstyle/server test` |
| Run a single test file | `pnpm --filter @openstyle/server test tests/config-route.test.ts` |
| Run Electron vitest (non-e2e) | `pnpm --filter @openstyle/electron test` |
| Run e2e tests | `pnpm --filter @openstyle/electron test:e2e` |

Gotchas:
- **Single-test filtering**: never add `--` before the path. `pnpm --filter @openstyle/server test -- tests/x.test.ts` silently drops the filter and runs all 68 files instead of one — omit the `--`.
- **Typecheck needs no prior build**: the electron tsconfig files map `@openstyle/stt` to its source, so `typecheck` works on a clean tree. The CI server build step stays, but typecheck no longer needs it.
- `pnpm build` on electron only runs `typecheck && electron-vite build` (produces `out/`, not an installable app). The platform `build:*` scripts skip typecheck by design (CI's macOS app job runs `pnpm build`, which typechecks, before the E2E) and need native toolchains: Xcode Command Line Tools (macOS/Swift), MSVC or MinGW (Windows), X11/XTest/GIO/uinput dev headers (Linux), and `python3.12` on `PATH` for the MLX ASR worker (macOS/Apple Silicon only).
- **`compile:native` warn-and-continues locally** when a helper can't build, but CI fails if `fluidaudio-diarize` is missing — always `ls apps/electron/resources/bin/darwin-arm64/` before trusting a local build. Swift helpers need an explicit macOS deployment target (`-target`) or they break in CI.
- **knip is a CI gate** (`pnpm run knip`, a step of the `Checks` job, runs on every PR that changes more than docs and `*.md`): any new file must be imported, or listed in `knip.jsonc` (`ignoreFiles` / workspace `entry`), or the Build & Test workflow fails. Renderer entries are enumerated explicitly in `knip.jsonc` — a new `.html` entry point needs an `entry` addition.
- **Biome ignores `specs/design/*.html`** and all `*.css` (`biome.json` `files.includes`); design mockups in `specs/design/` are verbatim source-of-truth artifacts — do not reformat or edit them.
- **Packaging lean-out is load-bearing and guarded** (`specs/lean-audit-2026-09.md` T0): `electron-builder.yml` ships neither `native/**` nor `node_modules/**` — main and preload must stay self-contained bundles (`externalizeDeps: false` in `electron.vite.config.ts`, kept in lockstep with the exclusion). `apps/electron/scripts/check-bundled-requires.mjs` (CI runs it right after the build) fails on any `require()` outside `electron`/Node builtins/relative chunks, so a dependency that escapes bundling breaks the build instead of shipping a dead `window.api`. The asar should stay ~9 MiB — if a package balloons, re-walk the asar header before shipping.
- **Port-4649 isolation for e2e**: `launchOpenstyle` (`apps/electron/tests/helpers/e2e-app.ts`) starts the app with a throwaway `OPENSTYLE_USER_DATA` and `OPENSTYLE_SERVER_PORT=<free port>`. With both set, main skips the 4649 boot probe and runs its embedded server on that port (`src/main/server-host.ts`), so the suites run next to an installed app and never touch its DB. Main ignores `OPENSTYLE_SERVER_PORT` without `OPENSTYLE_USER_DATA` (a second server on the real profile DB is never wanted). Tests reach the server with `embeddedServerUrl(app)`, never a hard-coded 4649. `OPENSTYLE_E2E_SERVER_URL` (+ `OPENSTYLE_E2E_SERVER_TOKEN`) still points `import-screen`, `meeting-import`, `meeting-cancel-transcribe` at a standalone isolated server. Start that server with `cwd=apps/electron`: the bundled ffmpeg (and the diarize binary/model) resolve via candidate lists that include `process.cwd()/resources/...` (`apps/server/src/lib/audio/decode.ts`, `lib/meetings/diarize.ts`) — run from `apps/server` they'd miss at decode time.
- e2e runs in CI on `macos-14` (job `Test (macOS app + E2E)`) after a full electron build, so the Mac-only specs run there; locally it needs the app built first (command in the live-testing skill). On macOS, `OPENSTYLE_E2E=1` turns on quiet mode (`quietE2E` in `src/main/index.ts`): no dock or tray icon, no focus steal, no always-on-top, no notifications, windows at opacity 0 and hidden in Mission Control.
- **CI scope** (`.github/workflows/build.yml`): a PR runs `Checks` (Linux) and the macOS app + E2E job, with path filters (a PR that changes only docs and `*.md` skips both). A push to `main` runs only `cache-warm.yml` (it saves the native-helper cache and the Rust build cache of `apps/mac` for PR runs, no tests; a PR only restores the Rust cache). A `release/**` push and a manual run (`gh workflow run build.yml --ref <branch> -f package=true|false`) run everything; with `package=true` they build, sign and notarize the package. A PR never builds the package, also when it changes packaging files: use a manual run with `package=true` to check packaging before the release. `CI Status` is the required check; a job skipped by design counts as a pass.

Releases: use the release skill at `.claude/skills/release/SKILL.md`. The automated Craft release train (`gh workflow run release.yml -f version=auto` → Build & Test on `release/<version>` → label the publish-request issue `accepted` → `publish.yml` publishes and merges) is the primary path and is proven end-to-end since v1.1.1; the manual `gh release create` procedure at the bottom of that skill is the fallback for when the GitHub App secrets break. Releases ship 4 assets (dmg, arm64 zip, `latest-mac.yml`, the mlx_asr_worker tarball) with a bare semver tag, no `v` prefix — auto-update reads `latest-mac.yml`, so a filename mismatch silently breaks it. Version + changelog live in `apps/electron/package.json` and `CHANGELOG.md`.

## Branch lifecycle (hard rules)

Every branch is born with a pushed draft PR (Goal, Spec, Owner, Done when). At most 2 open PRs. Only the coordinator creates, pushes and merges branches; pi children and subagents never do. `main` is protected: PR + green `CI Status`, squash only, auto-merge, branch deleted on merge. Run `bash scripts/branch-status.sh` at session start and before new work; fix every `!!` line first. Details: `.claude/skills/branch-lifecycle/SKILL.md`.

Work is tracked in the GitHub Project (https://github.com/users/Maheidem/projects/1). Each branch links its issue. New follow-ups go in as issues.

Every `gh` call runs as the Maheidem profile: prefix it with `GH_TOKEN="$(gh auth token -u Maheidem)"`. The guard hook (`scripts/guard-hook.sh`, rule g) blocks any other `gh` call.

## Agent skills (`.claude/skills/`)

Repeatable procedures live as skills. Check them before you start a task; do not rediscover a proven method.

| Skill | Use it for |
|---|---|
| `release` | Ship a desktop release (Craft train, accept the publish issue, verify the feed). |
| `live-testing` | Run the real app and server in isolation: port 4649 rule, `cwd=apps/electron`, MLX worker lookup, seeding, screenshots, cleanup by PID. |
| `site-captures` | Refresh the landing page screenshots and pill video (`node scripts/site-captures/capture.mjs`). |
| `meeting-benchmarks` | Measure meeting transcription on real meetings, read-only, numbers only, against the recorded baseline. |
| `silver-gold` | Build and check the silver gold span keys (ASR witness vote) and score the app or ASR arms against them (`scripts/meeting-v2/eval/silver/`). |
| `eval-lab` | Turn knobs on meeting ASR: run grids on the frozen private corpus, log each cell to MLflow with a full snapshot, then `pnpm lab best` / `compare` (`scripts/meeting-v2/eval/lab/`). |
| `branch-lifecycle` | Branch rules: draft PR at birth, WIP limit 2, session-start check (`scripts/branch-status.sh`, `--fix` closes out merged PRs), auto-merge, cleanup. |
| `council` | Judge a meeting quality change with three independent judges (Claude, pi, Codex); release only on consensus (`scripts/council.sh`). |
| `pi-briefs` | Delegate work to pi children (local model): brief template, time box, known failure modes. |

pi children start without skills or context files, so every pi brief must name the skill files to read first.

**pi sessions** load `.agents/skills/` (see its `README.md`): pi-only skills are real `pi-*` folders there (start with `pi-ship-flow`; a feature or fix: `pi-feature`; a release: `pi-release`); Claude Code skills are shared with pi by symlink. Helper scripts for every step: `scripts/branch-start.sh`, `scripts/branch-ship.sh`, `scripts/release-local.sh` (selects Node 22 itself), `scripts/release-verify.sh`.

**Long runs go to delegated children** (owner rule, 2026-12-02): tests, E2E, builds, the CI wait of `branch-ship.sh` and release runs start in a background child (pi `delegate`, Claude subagent). The coordinator watches progress and acts on the report; it does not block on a 15-minute command.

## Proof rule for UI changes (owner rule, 2026-12-02)

A change to a UI interaction ships with a Playwright E2E that does the user action on realistic data (for example one speaker with many transcript lines) and checks what the user sees. The test must fail with the fix removed and pass with it, and the PR body records both results. Unit tests of helper functions do not count as proof. A visible UI change also gets a high-fidelity prototype board from a real DOM snapshot before code (`prototype-snapshot` skill) and a real-life QA run in the isolated app with an evidence folder before ship (pi: `pi-feature` sections 1b and 4b). Why: PR #449 (click a "Them N" chip to rename the speaker) shipped in 3.1.0-alpha.6 with helper unit tests only. In the app the click did nothing, because every line of the speaker opened its popover at once and they closed each other.

## LLM design ethos (owner rule, 2026-10-26)

**Specialization over over-prompting.** The app runs small local models (Gemma 4 E2B by default). A small model does one focused job well and many jobs badly. This rule applies to every LLM feature in the app.

- Give each LLM call one narrow job, with a short prompt and its own tests.
- Use plain code for rule-like work (digits, dates, money, contact info, symbols, line commands, list markers). Do not ask the model to do it.
- When a small model does a job badly, split the job into stages. Do not add more rules or examples to the same prompt.
- Measure each stage alone, and measure the whole pipeline against the current one (bench, gold meetings, blind judge).

Why: on 2026-10-26 a 333-word focused dictation prompt beat the ~4k-token multi-job prompt (E2B 36 vs 32 of 108 bench passes, E4B 60 vs 40; blind judge 13 vs 2 on E2B). Details: `specs/llm-runtime-tuning.md`.

## New model rule (owner rule, 2026-10-30, HARD)

Before you add any new LLM model or model family (a built-in catalog entry, a built-in profile, or an auto-pick name rule), research and validate its ideal inference parameters:

- Parameters: temperature, top_p, top_k, min_p, repetition penalty, presence penalty, thinking switches (`enable_thinking`, `reasoning_effort` levels, `preserve_thinking`), stop tokens, context window.
- Use at least 2 independent sources for each value. Read each source as raw text: the official model card README, `generation_config.json`, the chat template itself, then the Unsloth docs, then Ollama, vLLM and llama.cpp.
- Each version and size can differ (Qwen 3.5, 3.6 and 3.8 do). Do not copy a value from a neighbour model.
- Record the quotes and the URLs. List each conflict and say which source wins.
- Add both a Thinking and an Instruct built-in profile.
- Never copy `max_tokens` from a vendor page. It stays derived from the task and below the context window.
- The stored profile keeps the vendor temperature (the research record). The Auto path (no user link) sends the Instruct profile with `temperature` 0 for every stage (owner decision 2026-10-30, `specs/llm-runtime-tuning.md` section 13.1). A linked profile sends its stored values.

The steps, the source order and the test are in `.claude/skills/model-catalog/SKILL.md`, section "Validate the inference parameters".

## Diagram conventions (owner rule, 2026-10-31)

Applies to every diagram in `specs/`, PR bodies and docs (Mermaid first).

- One node per stage. The node shows the stage number, the type (`[CODE]` or `[LLM call]`) and a one-line contract: inputs, outputs, schema or caps. No file paths in a node.
- Edges carry the condition in plain words ("no rows, round < max", "invalid JSON").
- Draw fallbacks and every terminal outcome (each exit of the flow is a node).
- A loop shows its bound (rounds, retries, deadline).
- Mark LLM calls so they are visible at a glance (the type tag and a distinct node text).
- Move detail out by reference: the diagram names the spec section, not the code.
- One diagram per concern, at most about 20 nodes. Split a bigger flow.
- Test: a reviewer can count the LLM calls, the retries and every exit from the diagram alone.

## UI conventions

- Design tokens and the accent discipline live in `specs/design-system.md` and `apps/electron/src/renderer/src/globals.css`. The accent is deliberately **neutral grey**; `--accent-passive-tint`/`--accent-passive-ink` (blue) are the only sanctioned blue fills (selection, speaker/diarization chips), `--live` (coral) is **recording/live only**, and `--destructive` is kept distinct from both. Check that file before styling, and `specs/design/reskin-mockups.html` for pixel-level truth.
- i18n: 7 locales (`de,en,es,fr,it,ja,pt`) plus `template.json`; follow `apps/electron/src/renderer/src/locales/README.md` — copy the template, never translate `{{placeholders}}`. New user-facing strings go through `t()`, not hardcoded.

## Engineering specs & audits (`specs/`)

Internal design docs, technical specs, and audits written before/alongside
implementation live in [`specs/`](specs/). Consult them for the *why* behind
refactors and the investigation trail for past changes — they're high-quality
context when working on a related area. Current areas:

- Meeting Mode chain (read in order): `meeting-mode.md`, `meeting-diarization.md`,
  `meeting-transcription-quality.md`, `meeting-speaker-naming.md`; sibling feature:
  `meeting-import.md` (import an existing recording as a meeting).
- Other technical specs: `llm-task-profiles.md`, `dictation-language-hotkeys.md`,
  `design-system.md`, `voice-pill-motion.md`, `model-experience-redesign.md`,
  `redesign-models-page.md`, `redesign-model-selection-modal.md`,
  `mlx-hub-download-migration.md`, `hf-hub-download-adoption.md`,
  `freestyle-transcribe-ui-refactor.md`, `import-streaming.md`,
  `meeting-import.md`.
- Audits: `openstyle-separation-audit.md` (what still ties openstyle to upstream
  freestyle-voice/freestyle), `app-stability/app-stability-audit.md`,
  `language-setting-audit.md`, `transcription-audit.md`, and
  `lean-audit-2026-09.md` (the lean/faster audit behind the 2.6.1/2.7.x
  size + control wins; read its §7 trap list before touching packaging,
  the pill, or the batch timeout).
- Forward-looking: `roadmap-2026-08.md` (post-2.3.0 research; note its own
  methodology warning that `README.md`/`AGENTS.md` baselines lag the code).

House convention: non-trivial features land a spec in `specs/` first, written
against `file:line` citations of the tree at that moment, then the implementation
follows it. Those citations go stale fast — re-verify against the code before
implementing from one. Some specs also predate the v1.0.0 cloud cut and describe
since-removed cloud features with no removal annotation (e.g.
`freestyle-cloud-auth.md`, `cloud/support-freestyle-cloud.md`); cross-check
against `README.md` before treating one as current. `specs/` is **internal
engineering documentation only** — there is no user-facing docs site; it was
removed outright in that cut (see `README.md`'s removed-vs-kept list), since
docs describing a gone cloud product were judged worse than none.
