# Openstyle Native macOS Migration Specification (Swift + Rust)

- **Status:** Draft (Phase 0 Foundation)
- **Owner:** `style-ecosystem-orchestrator`
- **Contributors:** `openstyle-worker`, `openstyle-designsystem-keeper`, `turnstyle-worker`
- **ECC Arbitration:** `style-ecosystem-ecc-agent` (`msg_6256f16cb17541c0a046aedd8780af3a`)
- **Date:** 2026-12-31
- **Design System Authority:** `openstyle-design-system` (`openstyle-designsystem-keeper`)

---

## 1. Goal and Motivation

Openstyle Desktop (`3.3.0`) delivers a rich local-first dictation, meeting-notes, transcription, and Ask/RAG feature set on Apple Silicon, but its Electron + Node + Playwright architecture makes UI and E2E testing slow, brittle, and expensive to maintain.

Turnstyle (`local-ai-chat`, `1.8.1`) has proven a faster, cleaner, and far more testable macOS architecture:
- **Rust core** (`Cargo` workspace + `UniFFI 0.33.0` + `rusqlite` + `reqwest` + `tokio`) owning all business logic, persistence, and network/provider protocols;
- **Native macOS shell** (`SwiftUI` + `AppKit` + `XcodeGen`) for thin UI, OS integrations, and high-throughput text/transcript views;
- **Deterministic, quiet, fast test harness** (`cargo nextest` + local fake servers + hosted `TEST_HOST` Swift screen tests with `Quiet.swift` and `Screen.swift`).

This specification defines the migration of Openstyle Desktop to Turnstyle's **Swift + Rust** technical stack inside `apps/mac/`, while enforcing **100% compliance with `openstyle-design-system`** (never copying Turnstyle's visual appearance) and **measured AI/ML/audio parity** before retiring Electron.

---

## 2. Architectural Definition

> **Model:** Native macOS App Runtime (`Swift` + `Rust` via `UniFFI 0.33.0`) + **Supervised External Workers**.
> Electron (`apps/electron` + `apps/server`) remains intact and shippable on `main` until `apps/mac` reaches full measured parity.

### 2.1 Why NO Temporary Node.js Sidecar in `apps/mac`

Embedding `apps/server` (Node.js) as a temporary sidecar inside `apps/mac` is **rejected**:
1. Reintroduces Node runtime bundling, signing, and notarization overhead;
2. Creates dual-owner risks on `freestyle.db` (SQLite schema 68);
3. Forces throwaway HTTP loopback glue that must later be rewritten to UniFFI;
4. Compromises Turnstyle's deterministic, zero-flakiness `cargo nextest` + hosted Swift test loop.

Instead, `apps/mac` is built in **vertical slices**, directly on Swift + Rust from commit 1.

### 2.2 Layer Responsibilities

| Layer | Technology | Owns | Must NOT Own |
|---|---|---|---|
| **Core (`apps/mac/crates/`)** | Rust (edition 2024, multi-crate Cargo workspace, `uniffi = "=0.33.0"`, `tokio`, `rusqlite`, `reqwest`, `rmcp`) | Domain state machines, SQLite schema/queries/FTS5/`vec0`, settings, history, vocabulary, dictation pipeline, cloud STT/LLM providers, vocab bias & leak guard, Meeting Mode (segmenter, VAD, merge, retention, speaker names, workflow checkpoints, LLM inspector), Ask & hybrid retrieval, external worker supervision, MCP server | AppKit/SwiftUI UI state, macOS Keychain implementation, per-sample raw audio streams across FFI |
| **App (`apps/mac/app/`)** | Swift (SwiftUI + AppKit, XcodeGen, `OpenstyleDesignSystem` SwiftPM) | Windows (`NSWindow + NSHostingView`), nonactivating overlays (`NSPanel`: Voice Pill, Meeting Capsule, Ask Bubble), Menu Bar / Tray Popover, AppKit hot paths (`NSTableView + TextKit 1` for long transcripts, `NSTextView` for editors), `@MainActor @Observable` view models, `SecretStore` (Keychain in prod / `MemorySecrets` in tests), macOS permissions & mic capture | Business logic, direct SQLite access, provider HTTP calls, hardcoded colors/fonts/radii/icons |
| **Supervised External Workers** | Existing decoupled runtimes supervised by Rust | MLX Python worker (`mlx_asr_server.py`, PyInstaller — JSON stdin/stdout for ASR, local HTTP for LLM/embed/rerank), `whisper-server` (HTTP), `ffmpeg` (file-to-file audio decode), and initially the existing compiled Swift OS/CoreML helpers (`macos-key-listener`, `macos-fast-paste`, `macos-meeting-capture`, `macos-system-audio`, `macos-media-control`, `macos-output-volume`, `macos-calendar`, `macos-click-watcher`, `coreml-asr`, `fluidaudio-diarize`) | Direct DB writes, UI rendering |

### 2.3 Swift ↔ Rust Boundary Rules

- **Pin `uniffi = "=0.33.0"`** across workspace and `tools/bindgen` (exact version match required).
- **`[profile.release]` MUST keep `panic = "unwind"`** (UniFFI converts panics into Swift errors; `abort` crashes the app) and `strip = "debuginfo"` (so `uniffi-bindgen` reads metadata from `libopenstyle_ffi.a`; Xcode strips symbols only on the final Release bundle).
- **Pull-based streaming:** Long-running streams (live transcription, LLM token streaming, workflow progress) use Turnstyle's pull model (`next()` coalesced to ≤16 ms batches) for natural backpressure on `@MainActor`.
- **No per-sample PCM over UniFFI:** Audio capture writes WAV segments to disk (handing Rust file paths) or sends chunked frames (100–250 ms PCM buffers, 4–10 calls/sec) for streaming providers.
- **Supervised Swift helpers first:** Existing Swift OS/CoreML helpers remain crash-isolated supervised processes in Phases 0–1; promoting any helper in-process requires an explicit spike proving crash isolation, TCC permission stability, and lifecycle safety.

### 2.4 Multi-Crate Rust Workspace Layout (`apps/mac/`)

```text
apps/mac/
├── Cargo.toml                       # Workspace (resolver = "3", edition = "2024")
├── rust-toolchain.toml              # Pinned Rust toolchain
├── scripts/
│   ├── core                         # cargo build openstyle-ffi + uniffi-bindgen + conditional copy
│   ├── build                        # scripts/core + xcodegen + xcodebuild
│   └── screens                      # cargo build fake-providers + parallel hosted screen tests
├── crates/
│   ├── openstyle-model/             # Shared UniFFI Records/Enums/Errors
│   ├── openstyle-db/                # rusqlite (bundled, backup, load_extension) + FTS5 + vec0.dylib
│   ├── openstyle-providers/         # Cloud/local STT & LLM HTTP/WS clients, task profiles, leak guard
│   ├── openstyle-meetings/          # Segmenter, VAD, merge, retention, speaker names, workflow engine
│   ├── openstyle-search/            # Hybrid FTS5 + sqlite-vec retrieval, Ask engine, citations
│   ├── openstyle-workers/           # Process supervision (MLX worker, whisper-server, ffmpeg, helpers)
│   ├── openstyle-mcp/               # rmcp MCP server (drop-in replacement for ELECTRON_RUN_AS_NODE)
│   └── openstyle-core/              # Top-level Core/Session facade + UniFFI exports
├── core-ffi/                        # staticlib wrapper (libopenstyle_ffi.a)
├── tools/
│   ├── bindgen/                     # uniffi_bindgen_main CLI
│   └── eval-cli/                    # Headless bridge for meeting-benchmarks, meeting-eval, chat-eval
├── tests/
│   └── fake-providers/              # Deterministic local fake STT/LLM HTTP/WS server
└── app/
    ├── project.yml                  # XcodeGen specification (macOS 15.0+, arm64, Hardened Runtime)
    ├── Entitlements/
    │   └── Openstyle.entitlements   # com.apple.security.device.audio-input, etc.
    ├── Sources/
    │   ├── App/                     # main.swift, AppDelegate, window/panel orchestration, SecretStore
    │   ├── Model/                   # @MainActor @Observable AppModel + feature stores
    │   ├── Features/                # Thin SwiftUI/AppKit views (Dictation, Meetings, Ask, Settings, ...)
    │   └── Generated/               # UniFFI Swift bindings + ffi/module.modulemap (checked into git)
    └── Tests/
        ├── Quiet.swift              # NSPrincipalClass quiet harness (no focus/clipboard theft)
        ├── Screen.swift             # Per-test isolated --data dir + fake-providers + MemorySecrets
        └── FoundationTests.swift    # Smoke + screen tests
```

---

## 3. 100% Design System Compliance Contract

> **Visual Reference:** `openstyle-design-system` + `feat/design-system-v1` (NEVER Electron `main` `3.3.0`, and NEVER Turnstyle's `Kit.swift` appearance).
> **Gatekeeper:** `openstyle-designsystem-keeper` holds blocking approval over all UI, UX, tokens, components, and icons.

### 3.1 Non-Negotiable Visual Differences from Turnstyle

Turnstyle's `Kit.swift` **MUST NOT** be copied visually into Openstyle:
- **Typography:** Openstyle uses bundled `Space Grotesk` (500 titles), `Urbanist` (body), and `JetBrains Mono` (timers with tabular numerals, timestamps, uppercase 11.5/600 section labels) — NOT system font.
- **Geometry:** Openstyle buttons use pill radius `999` (not Turnstyle `7`/`14`); cards use radius `10` with zero resting shadow (not Turnstyle `12`); shell sidebar is `220 px`.
- **Colors & Semantics:**
  - Light/Dark surfaces, borders, text, focus blue (`#2563EB` / `#5B8DEF`), feedback, and speaker 1–4 strictly from `tokens/tokens.json`.
  - **Coral (`#C5352C` / `#F07B72`, brand `#E4574D`) is strictly reserved for live recording** — never for progress bars, filled buttons, or card borders.
  - **Voice Pill & Meeting Capsule** are always dark (`#19181A` / `#F5F1E4`); **Tray Popover & Ask Bubble** follow the active theme.
  - **Reduced Motion & Reduced Transparency** must be respected natively (`@Environment(\.accessibilityReduceMotion)` / `accessibilityReduceTransparency`).

### 3.2 Approved Native Platform Contract (`openstyle-designsystem-keeper`)

1. **Icons — Closed Catalog Model (c):**
   - **SF Symbols** is the default icon set on native macOS (explicitly approved platform difference vs Electron's Lucide icons — must NOT be flagged as visual regression in side-by-side comparisons).
   - Canonical Lucide → SF Symbols mapping lives in `openstyle-design-system/icons/desktop-macos.json` (each entry specifies `id`, `sfSymbol`, size, usage, and source Lucide name; shared meanings use the same SF Symbol as Turnstyle, e.g. copy = `square.on.square`).
   - Custom vectors are permitted **only** for brand elements (5-bar mark with coral peak, live equalizer) or concepts with no suitable SF Symbol, each requiring keeper approval and written rationale.
   - Any icon outside `icons/desktop-macos.json` fails automated verification.
2. **Dedicated Native Consumer (`consumers/desktop-macos.json`):**
   - `platform: "macos-swiftui"`, referencing `components/desktop-macos.json` (with `swiftName`) and `icons/desktop-macos.json`.
   - `knownDrift: []` and `max: 0` on every rule from Day 1.
   - Created immediately after `apps/mac/` exists so `npm run check` passes without missing-folder errors.
   - `consumers/desktop.json` remains for Electron until cutover.
3. **Coordinated `tokens.json` Batch Update (before first product screen):**
   - Single coordinated update with `openstyle-mobile-worker` (minimizing mobile sync churn): add `"macos-swiftui"`, desktop typography scale, window material/vibrancy tokens, dark elevated surface (`#24272D`), shadow/motion tokens, and the 5 approved neutral folder colors (`slate`, `sage`, `ochre`, `plum`, `sand`).
4. **Generated Swift Package (`openstyle-design-system/swift/`):**
   - Generator `tokens.json → Tokens.swift` (light/dark colors, typography, radii, spacing, shadows, motion).
   - Shared SwiftPM package `OpenstyleDesignSystem` bundling `Space Grotesk`, `Urbanist`, `JetBrains Mono`, and product-themed primitives, pinned by tag/commit in `apps/mac`.
5. **Dual CI + Visual Enforcement Gate:**
   - **Static CI:** expanded `check.mjs` rejecting raw colors/fonts/radii/spacing outside tokens, raw SwiftUI controls in feature screens, unapproved icons, coral outside live recording, and generated `Tokens.swift` drift.
   - **Visual Review:** every UI PR must attach real SwiftUI screenshots (Light, Dark, key states, Accessibility) and receive an explicit `openstyle-designsystem-keeper` approval artifact. **No product screen enters `apps/mac` before Phase 0 DS prerequisites complete.**

---

## 4. Platform, Identity, Packaging, and Data Invariants

| Invariant | Decision / Rule | Status |
|---|---|---|
| **Minimum macOS & Arch** | **macOS 15.0+ (`arm64`)** — matches `coreml-asr/Package.swift` and GitHub runner `macos-15`, avoiding Turnstyle's macOS 27.0 cliff. macOS 26/27 APIs gated behind `#available`. | **Confirmed** for Phase 1 and later: reported by `style-ecosystem-orchestrator` on 2026-12-31 from the instruction of the owner to go on (drops macOS 14 & Intel) |
| **Signing & Hardened Runtime** | `ENABLE_HARDENED_RUNTIME: YES`, Developer ID Team `XQV5VD8YW3`, `Openstyle.entitlements` (`com.apple.security.device.audio-input`, `NSMicrophoneUsageDescription`, etc.), notarized DMG from early phases. | Required |
| **Dev/CI Isolation (Mandatory)** | `--data <dir>`, dev bundle id `com.openstyle.app.native-dev`, `MemorySecrets()`, and isolated dev model cache are **mandatory** in dev, CI, and tests — never optional. | Required |
| **Model Cache Coexistence** | Production cutover preserves `~/.cache/freestyle` (avoids re-downloading GBs of models). During parallel transition with Electron, dev builds use an isolated cache path or lockfile coordination to prevent concurrent write corruption. | Required |
| **Production Identity Cutover** | Final release preserves `com.openstyle.app` and Team `XQV5VD8YW3` so existing users keep macOS TCC grants (microphone, accessibility, system audio, calendar). | Required |
| **SQLite Schema 68 Cutover** | Cutover requires stopped app, full backup **including WAL**, transactional migration, schema/FTS5/`vec0` verification, and tested rollback. `VACUUM INTO` is backup, not migration. | Required |
| **Secrets (`api_keys` / Keychain)** | `api_keys` stays read-compatible; migrating secrets to macOS Keychain is **out of scope** without explicit owner authorization. | Reserved to owner |
| **Auto-Updater & MCP Path** | Native release publishes compatible `latest-mac.yml` manifest for existing users, and ships a standalone Rust `rmcp` MCP server binary at the existing configured path (replacing `ELECTRON_RUN_AS_NODE`). | Required (Phase 3) |

---

## 5. Fast, Deterministic Testing & Quality Engineering

Adopting Turnstyle's proven test architecture plus Openstyle's AI/ML eval gates:

1. **Rust Core Tests (`cargo nextest`):** All domain, DB, provider, merge, search, and workflow logic tested headlessly against `tests/fake-providers` (zero external network or real models; target <30 s).
2. **Hosted Swift Screen Tests (`TEST_HOST`):**
   - Single unit-test bundle hosted inside Debug `Openstyle.app` (`INFOPLIST_KEY_NSPrincipalClass: Quiet`, Debug post-build `LSUIElement = true`, `AppDelegate.testing` early return so real user data is never touched).
   - Every test gets a fresh temporary `--data` directory, local `fake-providers`, and `MemorySecrets()`.
   - Interactions run via Accessibility identifiers; any unlabeled interactive control fails the test.
   - Parallel execution across 4 workers (`xcodebuild ... -parallel-testing-enabled YES -parallel-testing-worker-count 4`).
3. **Turnstyle Performance & AppKit Guardrails (from `docs/ledger/LEDGER.md`):**
   - Use AppKit `NSTableView` + custom TextKit 1 drawing for long transcripts (never `NSTextBlock`, avoiding 30 ms/line stalls — Turnstyle F-172; never `NSHostingView` inside high-frequency scrolling rows).
   - Never attach unbounded `withAnimation` loops to window-affecting layouts (F-183).
   - Handle drag-and-drop cleanly when `NSTextView` is present (F-179).
   - Flush/commit focused text fields on app termination (F-113).
4. **AI/ML & Audio Parity Gates (`tools/eval-cli`):**
   - `tools/eval-cli` exposes the Rust core to Openstyle's existing private benchmark/eval suites (`meeting-benchmarks`, `meeting-eval`, `chat-eval`) so every ported ML/audio pipeline is measured quantitatively against Electron 3.3.0 baselines before cutover.

---

## 6. Phased Vertical-Slice Delivery Roadmap

### Phase 0 — Foundation & Mandatory Proof Spikes
- **Deliverables:**
  1. `apps/mac/` compiling scaffold (multi-crate Cargo workspace + `uniffi = "=0.33.0"` + `scripts/core` + `app/project.yml` + `Quiet.swift` hosted test proving Swift ↔ Rust roundtrip).
  2. **Spike 0.1 (SQLite Schema 68 + `sqlite-vec`):** Rust `openstyle-db` opening an isolated copy of `freestyle.db` (schema 68), loading `vec0.dylib v0.1.9`, querying/writing FTS5 (`trigram`, `unicode61`) and `meeting_chunk_vec`, and proving safe backup + rollback.
  3. **Spike 0.2 (Design System Swift Foundation):** Batch `tokens.json` update, `Tokens.swift` generator, `OpenstyleDesignSystem` SwiftPM package with bundled fonts, `consumers/desktop-macos.json` + `icons/desktop-macos.json` + `components/desktop-macos.json`, expanded `check.mjs` in CI.
  4. **Spike 0.3 (Audio & Helpers):** Native Swift mic capture (16 kHz mono PCM16) + supervised helper lifecycle check (`macos-key-listener`, `macos-fast-paste`, `macos-meeting-capture`).
- **Exit Gate:** `cargo nextest` green, hosted Swift test green, Spike 0.1–0.3 verified with evidence, `openstyle-designsystem-keeper` signs off DS Swift package + CI check.

### Phase 1 — Dictation Vertical Slice

Three pull requests, in this order (`style-ecosystem-orchestrator`, 2026-12-31):

- **1A, engine without screens** (`feat/native-mac-dictation-core`): `openstyle-providers` (language, vocabulary bias, text rules, batch speech-to-text, cleanup), `settings`, `vocabulary` and `transcription_history` in schema 68, the UniFFI dictation API, and recorder to history in the hosted tests. Parity is measured against the TypeScript code.
- **1B, shell and capture:** sidebar, Voice Pill, tray panel, hotkeys, fast paste, History, Vocabulary. Visual review by the keeper.
- **1C, settings:** Tone, Models, Settings, Onboarding, streaming.

- **Deliverables:** App shell (220 px sidebar) + always-dark Voice Pill (`voice-pill-motion.md`) + Tray Popover + Global & per-language hotkeys + Mic capture + Fast-Paste + Local/Cloud STT (`mlx-asr`, `coreml-asr`, `whisper-server`, cloud providers) + Vocab bias & `stripVocabLeak()` + LLM cleanup (task profiles) + History, Vocabulary, Tone, Models, Settings, Onboarding.
- **Exit Gate:** Full Rust + Swift screen test suites green; 0 DS static violations; light/dark visual approval by `openstyle-designsystem-keeper`; real dictation smoke test on isolated `--data`.

### Phase 2 — Meeting Mode Vertical Slice
- **Deliverables:** Meeting Capsule + Dual-channel capture (`macos-meeting-capture` / fallback) + Rust Segmenter/VAD/Merge/Retention + FluidAudio diarization + Speaker naming + Audio/Meeting Import (`ffmpeg`) + Meeting Enhance/Summarize workflow with checkpoints & LLM Inspector + EventKit calendar link.
- **Exit Gate:** `meeting-benchmarks` + `meeting-eval` + 3-judge council parity vs Electron 3.3.0 via `tools/eval-cli`; DS visual approval on all Meeting screens.
- **Exit Gate, closed with section 19** (`style-ecosystem-orchestrator`, 2027-01-01), in the place of the scores and the council. Both engines gave exactly the same result on nine real meetings: 48,579 words with no difference, and 251 of 251 questions and answers of the language model. With the same output, a council has no difference to judge. The folder with the answers of the owner (`~/.openstyle-eval`) is not there any more, so the scores cannot be made.

### Phase 3 — Ask, Search, Folders, People, MCP, Updater & Cutover
- **Deliverables:** Hybrid FTS5 + `vec0` retrieval + Ask engine & floating Ask Bubble + Folders/Open Items/People + standalone Rust `rmcp` MCP server + `latest-mac.yml` updater + Notarized DMG + Production DB cutover runbook.
- **Exit Gate:** `chat-eval` (190 gold questions, 147 retrieval queries) parity via `tools/eval-cli`; installed-app E2E checklist; ECC audit; owner release sign-off.

---

## 7. Governance & Agent Ownership

- **`style-ecosystem-orchestrator`:** Overall architecture, sequencing, AI/ML/audio audits, cross-repo coordination, and technical sign-off.
- **`openstyle-worker`:** Implementation of `apps/mac/` (Rust crates + Swift app + tests + CI) and branch/PR lifecycle execution in `Maheidem/openstyle`.
- **`openstyle-designsystem-keeper`:** Canonical tokens, `Tokens.swift` generator, `OpenstyleDesignSystem` SwiftPM package, `consumers/desktop-macos.json`, `icons/desktop-macos.json`, expanded `check.mjs`, and blocking visual review of every screen.
- **`turnstyle-worker`:** Technical advisor for Swift/Rust/UniFFI/AppKit/Quiet/Screen patterns (no edits to `Maheidem/openstyle`).
- **`style-ecosystem-ecc-agent`:** Independent technical arbitration and evidence-based validation on disputes, risk gates, and parity claims.
- **`operator` (Marcos):** Product sign-off on macOS 15.0+/arm64 minimum target, `api_keys`/Keychain policy, and final release/installation on his primary Mac.

---

## 8. Phase 0 Evidence

Phase 0 is complete when PR #501 is on `main` with a green CI. What it does not prove is listed in each part below and moves to Phase 1.

### Spike 0.1 — SQLite schema 68 + FTS5 + `vec0` (2026-12-31): proven on fictional data

The server code of the Electron app makes and reads the test database (`apps/mac/tools/electron-db`, `node:sqlite`). Rust opens the same file (`crates/openstyle-db/src/electron.rs`). No test reads real data. Tests: `crates/openstyle-db/tests/electron.rs`.

| Claim | Test |
|---|---|
| Rust reads schema 68, `trigram`, contentless `unicode61` and `vec0` KNN | `reads_what_the_electron_app_wrote` |
| The Electron code reads what Rust wrote in all three indexes | `the_electron_app_reads_what_rust_wrote` |
| A backup includes the WAL. A copy of `freestyle.db` alone loses rows | `a_backup_has_the_wal_and_a_file_copy_does_not` |
| An additive migration rolls back completely after an SQL error or a broken foreign key, also in `vec0` | `a_failed_migration_changes_nothing` |
| A backup undoes a finished migration, and the Electron code reads the result | `a_backup_undoes_a_finished_migration` |

Findings:

- **The version is in the table `schema_version`, and `PRAGMA user_version` is 0.** A check of `user_version == 68` would refuse each real database.
- `vec0` refuses an `UPDATE` of `folder_id` (a partition key). A move is a delete and an insert, as in the server.
- `vec0.dylib` 0.1.9 from npm has an ad-hoc signature, and the Hardened Runtime loads only libraries of the same Team. Xcode copies it to `Contents/Frameworks` and signs it with the identity of the app. Proven with our Team and the Hardened Runtime: the hosted Debug tests load it (`testRustLoadsTheVectorLibraryOfTheApp`) and macOS refuses the npm copy (`testMacOSRefusesAVectorLibraryWithAForeignSignature`); `scripts/build Release` verifies the signature and runs `Openstyle --check`, which loads it without a window.
- An ad-hoc signature has no Team, so the Hardened Runtime also refuses `vec0.dylib` there. Ad-hoc builds (`ADHOC=1`, CI) run without the Hardened Runtime and skip the refusal test. Only a build with the certificate proves this point.
- Xcode adds `get-task-allow` to a build outside an archive, and Apple does not notarize that. The Release configuration turns it off. Notarization itself is not tried yet.
- Restore through the SQLite backup API and not through a file copy: an old `-wal` file beside a copied file can damage it.

Versions: SQLite 3.55.0 (bundled in `rusqlite` 0.44), `vec0` v0.1.9, SQLite 3.54.1 in Node 26 on the test Mac. One run, 20,000 chunks of 768 dimensions, 20 MB, test build (`cargo nextest run -p openstyle-db --run-ignored only --no-capture times`):

| Step | Time |
|---|---|
| Open with `vec0` | 0.4 ms |
| 20 nearest, all folders / one folder | 15.0 ms / 14.7 ms |
| Word search | 0.1 ms |
| Write one chunk (row, vector, words) | 0.3 ms |
| Backup and check | 38.5 ms |
| Migration and check | 19.2 ms |
| Restore and check | 71.4 ms |

### Spike 0.2 — Design System for Swift (2026-12-31): connected

- `OpenstyleDesignSystem` 1.1.0 (SwiftPM, exact version in `app/project.yml`, tag at `ecaa86e6`). `openstyle-designsystem-keeper` approved it with pictures in light and dark in [PR #1](https://github.com/Maheidem/openstyle-design-system/pull/1).
- The hosted tests prove that Space Grotesk, Urbanist and JetBrains Mono come from inside `Openstyle.app`, and that the colors follow light and dark. `Openstyle --check` proves the fonts in the Release build.
- `scripts/design` runs the checker of the same package version on `apps/mac`, locally and in the CI job `native-mac`: 0 new and 0 known deviations.
- **Not seen yet, by the limit of that approval:** hover, keyboard focus, VoiceOver, the blur in a real window, and motion. The first screen of Phase 1 needs its own approval.

### Spike 0.3 — Microphone and helpers (2026-12-31): proven with false devices, a false helper and four real helpers

- **Microphone** (`app/Sources/Audio/`, `app/Tests/RecorderTests.swift`): sources of 16, 24, 44.1 and 48 kHz, one or two channels, give 16 kHz mono PCM16 in chunks of 100 ms with the same length, tone and level. A change of rate during the recording keeps the time (issue #170). The WAV header is correct after each write.
- **Helpers** (`crates/openstyle-workers`): the four ready signals of the current helpers (JSON line, `READY` on the output, `READY` on the error output with audio frames, open port), time limit, restart with a growing delay and a limit, and a stop that leaves no process and no zombie, also for the children of a helper.
- **Real helpers** (`tests/helpers.rs`, compiled from `apps/electron/native`): `macos-click-watcher` starts, starts again after SIGKILL, and stops without a zombie. `macos-output-volume get`, `macos-media-control status` and `macos-meeting-capture --self-test` answer through `run`, for helpers that answer and end. On a Mac without a volume control or a media session, the test accepts the error text of the helper.
- **Not proven yet, for Phase 1 with the owner present:** the class `Microphone` with a real device, and `macos-key-listener`, `macos-fast-paste` and the capture mode of `macos-meeting-capture`. They need a macOS permission, and the paste helper types into the front app.
- `macos-key-listener` does not watch its input. If the app crashes, it stays alive. The MLX worker watches its input and stops.

## 9. Phase 1A Evidence (2026-12-31)

The dictation engine works from the sound of a false device to a row in the history (`app/Tests/DictationTests.swift`), without product screens.

**Parity is measured.** The Rust tests run the TypeScript code of the Electron app on the same fictional texts and compare each answer (`crates/openstyle-providers/tests/parity.rs`, `tools/electron-db/parity.mjs`). The texts are those of the TypeScript tests, and made ones from the words that the rules look for.

| Rule | Cases | Different |
|---|---|---|
| Clean speech and model text, vocabulary echo, count of changes | 30,546 | 0 |
| Languages | 17,514 | 0 |
| Vocabulary hint, 900 characters, context last | 392 | 0 |
| Numbers, dates, times, money | 29,164 | 0 |
| Addresses, lists, lines, layout, protected facts | 128,941 | 0 |
| Prompts, tone, target app | 450 | 0 |
| Token budget, cut and join of long texts | 16,987 | 0 |
| Server addresses | 14 | 0 |
| The whole staged pipeline with a fixed model | 7,291 | 0 |

Planted errors in the Rust rules make the comparison fail, so it is not blind. The requests to `openai`, `groq`, `openrouter`, `vercel` and an own server are compared with those that the Electron app sends (28 speech and 14 cleanup requests: all fields, the key, and the name and type of the file). The prompts, the model catalogs and the SQL of schema 68 are generated from the server source, and a test fails when they are old.

**Different on purpose:**

- The MLX worker always runs offline. A missing model is an error and never a silent download.
- A retired Groq model gets the reasoning option of its replacement. The Electron app chooses it by the old name.
- An own server address with a `/` at the end gives `/v1` and not `//v1`.
- A dictation can be cancelled at each moment, also before Rust starts it (`Cancel`). After the cancel returns, no row comes. The bridge does not pass the cancel of a Swift task on, so `DictationSession` does it.
- No request follows a redirect, so a key stays with its server. The text of a refusal is one line of at most 300 characters without words that look like a key.

**The same as in the Electron app, on purpose:** Low intensity needs no model for its work, but without a configured language model the text stays raw (`post-process.ts:503`; a test runs that function). A file for `gpt-live-transcribe` goes to `gpt-transcribe`, because the first one has no file API.

**Not there yet (section 11 brings the other providers, streaming, presets and new keys):**

- Cost, the ledger of model calls, and the later language check of a dictation without a language.

**Real local models (2026-12-31, by hand, `tests/fake-providers/tests/real.rs`).** The worker that ships with 3.3.0, offline, with synthetic speech and a temporary data folder. macOS blocked each write to the model caches and all network use of the worker, and the caches were the same before and after.

| Step, one run | Time |
|---|---|
| Qwen3-ASR 1.7B, first dictation with the start of the worker | 0.97 s |
| The same, warm, with a language and a vocabulary term | 0.14 s |
| With the cleanup by SenseNova-Loop 9B, first, with its start | 6.94 s |
| The same, warm | 0.66 s |
| Stop of both models. No process was left | 0.03 s |

Limits: the catalog copy of the speech model was not on this Mac. The test used the same model of another publisher, with its audio weights changed to 16 bits in a temporary folder. The default cleanup model, Gemma 4 E2B, was also not there.

**Not proven yet:** a real microphone, a real cloud, the real Whisper server, and the catalog copies of the default models.

## 10. Phase 1B Evidence (2026-12-31)

The path from the hotkey to the text in the other app: `macos-key-listener` → `keys.rs` → `DictationFlow` → recorder → `dictate` → clipboard → `macos-fast-paste`. `scripts/screens` runs it with the real core, pill window and clipboard code, and with false devices and helpers.

| Part | Where | Proof |
|---|---|---|
| Hotkeys, also for each language; hold and toggle | `openstyle-core/src/{keys,helpers}.rs` | 70,000 random lines for 14 hotkeys give the same result as `key-listener.ts`; a crash of the helper lets the key go |
| Paste, volume, media | `helpers.rs`, `System/TextOutput.swift` | False helpers. The old clipboard comes back: each item with each type that has readable data (`data(forType:)`), proven with text and HTML. A type without data, for example a promised file, does not. New content stays. After a failed paste the text stays |
| Voice Pill | `Shell/PillPanel.swift` | Never takes the keyboard. The window goes away only in `onEnd` |
| Queue, retry, cancel, silence, slow local model | `Dictation/DictationFlow.swift` | `FlowTests` |
| Cancel and end of the app during a paste; sound of other apps | `DictationFlow.swift`, `helpers.rs` | After a cancel, no text is pasted that was not already on its way. A hold and a give-back run one after the other. A failed give-back is tried again and not forgotten |
| Home, Dictations, Vocabulary, tray | `Screens/` | `PagesTests` presses the controls through the accessibility tree. A control without a name fails |
| End of the app | `AppDelegate.end` | The open form is saved, the sound comes back, no hotkey helper stays |

**Decisions:** the helpers stay supervised processes (section 2). "Dictations" is the history, as in `feat/design-system-v1`, so there is no second entry for it, and no entry for a page that does not exist yet. Escape for the tray uses the hotkey service of macOS, which needs no permission. A failed paste shows a card; the Electron app says nothing.

**Different from the Electron app, for now:** two dictations that overlap are cleaned and pasted one after the other, and not joined. Only the name of the app in front chooses the tone, not its window title or address. The pill is always at the lower edge of the screen with the pointer. Only English. No statistics, import, export or selection of several rows. No fallback hotkey when the helper does not start: it tries again each 60 seconds, and Home says it. If the app crashes while the volume is low, it stays low.

**Not proven yet, because a person must be there:** the real microphone, the real hotkey, a real paste, the pause of real media, the tones, the icon in the real menu bar, a click on the pill while another app is in front, the keyboard focus of the term form with VoiceOver on (in that mode, SwiftUI did not move it in a test), and Tab to the hidden actions of a row (a hidden test window never moves the focus to a button).

## 11. Phase 1C-core Evidence (2026-12-31)

All providers of dictation, live connections, and the contracts for the screens of 1C. No new screen.

| Part | Where (`crates/`) | Proof |
|---|---|---|
| Cleanup with `anthropic`, `google`, `mistral` | `openstyle-providers/src/http.rs` | 101 requests equal to those of the Electron app: address, key header, all fields, the rules of each model |
| Presets of the person | `sampling.rs` | 20,000 random settings, 0 different |
| Files to `deepgram`, `elevenlabs` | `speech.rs` | 20 requests equal |
| Files to `soniox`; `local-coreml` | `speech.rs`, `live.rs` | False provider and false worker only |
| Vocabulary hints of each engine | `bias.rs` | 1,100 cases, 0 different |
| Live `deepgram`, `elevenlabs`, `soniox`, `openai` | `stream.rs` | 4,000 random sessions give the same messages as the classes of the Electron app |
| Real socket, also through the recorder | `live.rs`, `openstyle-core/src/dictation.rs` | A false WebSocket provider gets all the sound; a cancel closes the connection |
| Model list and downloads | `models.rs` | A false Hugging Face: good, lost, wrong, changed, cancelled |
| Servers, keys, settings, tone rules, language hotkeys | `servers.rs`, `openstyle-core/src/setup.rs` | Rules compared with the server code, and `tests/fake-providers/tests/setup.rs` |

**A live connection never risks the recording.** The sound goes to the provider and into the file. The whole file goes out when the connection fails, when the provider does not take sound 10 seconds after the start, when 500 chunks (50 seconds, 1.6 MB) wait, when no text comes in 8 or 12 seconds after the end, and when the text is empty.

**API keys.** A new key goes to the secret store of Swift and never into the database. A key in `api_keys` or `own_servers` still works and is not copied. The app never changes these keys: a new one in the secret store comes first, and an empty one there hides the stored one. So a removed key stays readable in the database file. Error texts hide each `token=`, `key=` and the like.

**Downloads.** A cancel comes before the last step of a file or after it, never in the middle. A folder that is already there keeps all its files: only missing ones come in, and another version of a file stops the download. Names with `?`, `#`, `\`, control characters or `..` are refused. At most five redirects, only with TLS, and never to an address of this Mac or of a private network. A public name that leads to a private address is not found out. The app uses the Keychain (section 12), and the tests use memory.

**Different from the Electron app, on purpose:**

- No reconnect in the middle of a recording. The file has all the words; a new connection does not have the first ones.
- A part of the text at the end of the wait does not count. The file goes out.
- No connection stays open between two recordings.
- An empty last answer of Deepgram ends the wait at once.
- A cancelled download removes only its own unfinished file. The Electron app removes the whole model folder in the shared Hugging Face cache.
- The key for Google is in a header, also in the key check, and not in the address.
- The app in front goes to Soniox only when a tone needs it.
- A server address that is already in the list keeps its id and takes the new key.
- Two language hotkeys with the same keys in another order are the same hotkey.

**Not there yet:** deletion of a model, models that the person adds by name, the long cloud list of models.dev, a change of presets, proxy and own certificate, download of the MLX worker, and `coreml-asr` in the app bundle.

**Real servers (2026-12-31, by hand, `--run-ignored only` in `tests/live.rs` and `tests/setup.rs`).** With keys that do not exist and without sound: the live connections of the four providers and the key checks of eight clouds end in the refusal of the provider. This found one error that no false server showed: ElevenLabs refuses a token request without a length. The false server is now as strict. One public Whisper file (31 MB) came from Hugging Face into a temporary folder, with its hash checked.

**Not proven yet:** an accepted key, a real answer of a cloud, a real download of an MLX or Core ML model, the real `coreml-asr`, and the archive of Cohere Transcribe 2 Nano: its content has a fixed hash, so a false one is refused before the last steps.

## 12. Phase 1C-screens Evidence (2026-12-31)

Settings, Cleanup, Models and the first run, with `OpenstyleDesignSystem` 1.4.3. The tests press the controls through the accessibility tree (`SettingsTests`, `ModelsTests`), and `TEST_RUNNER_OPENSTYLE_EVIDENCE=<folder> scripts/screens` makes a light and a dark picture of each state.

| Page | What it does | Proof |
|---|---|---|
| Settings | Hotkey and activation, languages with their own hotkeys, translation, where the text goes, other sound, own tones, permissions, history, theme | Each choice is stored and the other pages know it at once |
| Cleanup | On or off, strength, own instructions, four tones, apps for a tone | The core takes each choice of the page. Unsaved instructions are saved at the end of the app |
| Models | Voice and language model from this Mac, a cloud or a server; downloads; keys; servers; memory | A false Hugging Face, cloud and server: good, slow, refused, cancelled |
| First run | Five steps. Each one can wait. It comes one time, and Settings shows it again | `testTheFirstRun` |

- **Shortcuts while one is recorded:** all global shortcuts are off. They come back after a cancel, another page, another app and a closed window. Two recorders can be open: the shortcuts come back after the last one. The views go with their window; the state is in `AppModel`.
- **A shorter time for the history** asks first when it deletes a dictation at once, and says how many. When it cannot count them, it saves nothing and says so.
- **Keys:** `KeychainSecrets` for the app, `MemorySecrets` for the tests and for `--check`. Each data folder has its own items: the name has 16 hex characters of the SHA-256 of its real path. No native app is installed anywhere yet, so there are no items under an older name to move. An error of the Keychain is not "no key": then no older key of the Electron app is used, a dictation says it, and the cleanup gives the words without a model. The database and the Keychain are two places, and no transaction covers both. A new server: first the key, then the row. When the row fails, the key goes away again. A removal: first the row, then the key. So an error or a crash in the middle can leave a secret for an id that no server has. It never leaves a server without the secret that hides an old key. When both places fail, the person sees both errors. When the key of a server cannot be read, the page of the models says it. It tries again when the person opens the page or comes back to the app, and never with a timer, because each try can open a dialog of macOS. The person sees when the Keychain does not save a key. A key is checked with its provider first; without a connection the person can save it anyway. A closed form saves nothing.
- **Honest limits on the page:** a model that this build cannot run says so and has no download. A tone rule for a website from the Electron app stays and says that this version looks only at the name of the app.

**Different from the Electron app, for now:** all tone tabs show without an advanced mode. No choice of the microphone, no position of the pill, no launch at login, no update channel, no proxy, no English or other language of the interface to choose, no presets of a model, no change between the cleanup built into a speech model and the one with AI, no deletion of a model. The first run has no try step.

**Not proven yet, because a person must be there:** the real Keychain (`OPENSTYLE_KEYCHAIN=1` runs a test that writes and removes one item of its own), the arrow keys on the memory slider (a hidden test window gives no focus; its steps through VoiceOver work), a hotkey recorded with real keys, and the panel for the languages.

## 13. Phase 2A-1 Evidence: the Rules of a Meeting (2026-12-31)

Phase 2A has four parts: 2A-1 the rules, 2A-2 recording and data, 2A-3 transcription, 2A-4 Enhance, Summarize and the eval tool. This is the first one. The crate `openstyle-meetings` has no files, network, database or model, and the app does not use it yet.

`tests/parity.rs` gives made input to the TypeScript of the Electron app (`tools/electron-db/meetings.mjs`) and to Rust. All texts, names and sounds in it are fictional.

| Rule | Module | Cases, 0 different |
|---|---|---|
| Two channels to one transcript: drift, loops, texts for silence, repeats, echo; Markdown | `merge.rs` | 4,000 meetings, 21,212 texts for silence, 12,007 loops |
| Pieces of speech by loudness, cut where the speaker changes | `segmenter.rs` | 540 made sounds at 8, 11 and 16 kHz |
| Words of one piece between two speakers | `align.rs` | 12,000, and 20,003 with odd times |
| Repeated words | `repeats.rs` | 12,007 |
| Names and roles of speakers, joined voices | `names.rs` | 4,000 meetings, 521 names, 2,000 meetings with two rows for a voice |
| Words for the speech model from the calendar and the context | `terms.rs` | 8,000 meetings, 16,000 lists |
| A track with a wrong sample rate | `repair.rs` | 4,000, and 3,000 with markers at 0 and -0 |
| The piece that tells the language | `segmenter.rs` | 4,000 |

Errors were planted in the rules, and each one made a test fail, with one exception: the join of A, B, A in `splitAlignedChunk` can never act, because a cut is always after the end of a turn. Rust does not have this rule. The ECC review confirmed it with 600,000 cases.

**Odd numbers.** The ECC review found faults with input that a good recording never has. They are corrected, and the test `odd_numbers` compares these cases with the TypeScript: words and turns that end before they start, `-0`, two rows for one voice, and numbers next to a half. `js::round` is the one place for `Math.round`, because `(x + 0.5).floor()` is wrong for 0.49999999999999994. The test `the_largest_times` proves that no time stops the app.

**Different from the Electron app, on purpose:**

- **Newer letters.** Node 26 knows Unicode 18, and the regular expressions of Rust (`regress`) know an older version. So 12,823 characters are letters or numbers only for Node: rare and historic scripts, for example U+A7DD. For all other characters the classes `\p{L}`, `\p{N}` and `\p{Lu}` are equal, and upper and lower case are equal for all 1,112,064 characters.
- **Half characters.** JavaScript can cut a character above U+FFFF, for example an emoji, in two halves. A Rust text cannot hold a half, so Rust never sends one to a provider. For the same reason a name from an address that starts with such a letter (𐐨) gets its capital letter in Rust and not in JavaScript.
- **Values without a meaning.** `NaN`, infinity, and `null` in the place of a missing value do not come from the database or the helpers. Rust has types for them and does not copy what JavaScript does. A number with many digits can differ in its last bit after JSON.

**Not here on purpose:** the environment variables `OPENSTYLE_ASR_ATTENDEE_NAME_FORM` and `OPENSTYLE_ASR_MAX_ATTENDEE_NAMES` of the Eval Lab. Rust uses their usual values, first names and 20 persons.

**Not proven yet:** a real recording. That comes with the eval tool in 2A-4.

## 14. Phase 2A-2 Evidence: Recording and Data of a Meeting (2026-12-31)

The core can record a meeting, import a file, read the calendar, and clean up after a crash. No screen uses it yet: that is phase 2B.

| Part | Where (`crates/`) | Proof |
|---|---|---|
| Choice of the microphone | `openstyle-meetings/src/devices.rs` | 20,000 cases equal to `meeting-devices.ts`, also the microphone of a Bluetooth headset that macOS chose by itself |
| Two tracks, repair after a crash and of a wrong rate | `tracks.rs` | The repaired sound is equal to that of the Electron app, sample by sample |
| Recorder | `recorder.rs` | 13 tests with a false capture helper: pause, longest time, lost microphone, faults |
| Rows of `meetings` | `openstyle-db/src/meetings.rs` | The real routes of the Electron app write the same 16 rows (`tools/electron-db/meeting-rows.mjs`) |
| Folder of a meeting | `folders.rs` | Links, folders of other meetings and apps, and what a crash leaves |
| End of the app | `works.rs` | Seven moments with a program that does not answer |
| Import | `import.rs` | A false `ffmpeg`, and by hand the real one with m4a, flac and a WAV file with 44.1 kHz |
| Calendar | `calendar.rs` | 6,000 cases equal to `calendar.ts` |
| API for Swift | `openstyle-core/src/meetings.rs` | `tests/fake-providers/tests/meetings.rs` |

**One capture helper (decided 2026-12-31 by the orchestrator).** Only `macos-meeting-capture` records. The Electron app also has a second way: a hidden browser window for the microphone, and `macos-system-audio`. A native app has no such window, both helpers use the same interface of macOS and the same permission, and two programs would bring two clocks again. So when the helper fails in a meeting, it starts again, and silence fills the gap in both tracks. After three failures in a row the recording ends as failed, and its sound stays. The price: on a Mac where this helper does not work, a recording does not start, and the person sees why.

**The sound of the person is safe:**

- The two channels are never mixed. Both files are on the disk every five seconds.
- A stop or a pause also takes the sound that is still on its way.
- The end of the app saves the recording, starts nothing new, stops `ffmpeg`, the calendar and the capture helper, and waits until each of them is gone. After a crash, the next start repairs the files and marks the meeting as interrupted.
- A recording locks its file. A second copy of the app does not touch a meeting that still runs.
- The app reads, changes and deletes sound only in `<data>/meetings/<id of the meeting>`. A copied database can name the folder of another app or meeting, and that stays as it is. The same is true when `meetings`, the folder of a meeting or one of its files is a link.
- A start makes the two locked files, then the row, and then it opens the microphone. So after a crash at any moment the next start finds the recording.
- A new folder holds the file `new` until its row is written. After a crash, the next start deletes only folders that have this file and no row.
- When the sound of an old meeting cannot be deleted, the meeting still shows it. The Electron app marks it as deleted.
- An import copies. The file of the person stays, and a cancel leaves nothing.

**Different from the Electron app, on purpose:**

- `sync.json` calls a new start of the helper `fallback`, as the Electron app calls its second way, so both apps read it.
- The calendar is asked only for the time around now, and not for the whole day. The result is the same event.
- At a start, spaces around a typed title go away, as they do in an import.
- An import gives no text of `ffmpeg` to a log, because it can hold the name of the file.
- When the row of a new meeting cannot be written, its new folder goes away, and the microphone never opens.
- The core chooses the id of a meeting, so the answer 409 of the Electron app cannot come from Swift. The error for it is `Conflict`.

**ECC review of `1348d9a8`.** It found links that lead out of the folder, work that started or went on after the end of the app, a long sound that `ffmpeg` writes before anybody looks at its size, a crash before the row, and a race at the start after a crash. All are corrected, each with a test. A file without a single sample is now a meeting of 0 milliseconds, as in the Electron app.

**Not there yet:** "Record when it starts", the deletion of a meeting, the live transcript, folders and tags. The helpers and `ffmpeg` are not in the app bundle, and the app has no text for the questions of macOS about the sound of the Mac and the calendar. All that comes with 2B.

**Not proven yet:** a real recording with the real helper and its permission, a real calendar, and a Bluetooth headset. The list of devices of the real helper was read by hand. It opens no device.

## 15. Phase 2A-3 Evidence: Transcription of a Meeting (2026-12-31)

The core makes a transcript of a recorded or imported meeting, finds the voices, and keeps their names. No screen uses it yet: that is phase 2B.

**The main proof.** `tests/fake-providers/tests/transcripts.rs` gives six made meetings to the real job of the Electron server (`tools/electron-db/meeting-rows.mjs`) and to Rust, with the same voices, the same speech detection, and a false speech model whose text tells the length of its sound. The rows of `meeting_segments`, `meeting_diarizer_turns`, `meeting_speakers` and `meetings` are equal, and so are the `transcript.md` files. The times of the rows are left out, and one difference is intended: see the language below. The meetings have good, failed, empty and filtered pieces, a drift between the channels, a second run with other voices, and names that are kept or lost.

| Part | Where (`crates/`) | Proof |
|---|---|---|
| Voice of each text | `openstyle-meetings/src/diarize.rs` | 8,000 cases equal to `diarize.ts` |
| Output of the speech detection | `diarize.rs` | 4,000 cases equal to `vad.ts`, also with parts of a millisecond and broken output |
| Names after a new run | `carry.rs` | 6,000 cases equal to `speaker-carry.ts` |
| Pieces to the speech model | `transcribe.rs` | The main proof, and tests for the faults |
| Rows | `openstyle-db/src/transcript.rs` | The main proof |
| The job and its API | `openstyle-core/src/transcripts.rs` | Cancel, retry, the end of the app, a dictation in the middle, names, language |

**Language: `whatlang` in the place of `tinyld`** (decided 2026-12-31 by the orchestrator). It is a Rust library under the MIT license, and it chooses only between the languages of the person. A test asks both with 50 short made sentences in Portuguese, English, Spanish, French and German, in 250 combinations: `whatlang` is right in 250, `tinyld` in 248. The set is small. When the text does not tell, the first language counts.

**One meeting has one job.** A transcription, a new try and a search for the voices share the same place, so two of them never work on one meeting. A dictation comes first: a meeting that needs a local program waits until 15 seconds have passed without a dictation. A cancel lets the piece on its way end, sends nothing more, and keeps what is done. It ends the search for the voices at once, also when the person started only that. The end of the app stops all of it and waits until each program is gone.

**Different from the Electron app, on purpose:**

- When the speech model does not answer the question for the language, nothing is stored, and the next run asks again. The Electron app stores the first language, and it stays until the person changes it.
- A wrong key or a missing model (HTTP 401, 403 or 404) ends the run at the first piece. The Electron app tries each piece three times.
- **A model that cannot find a language**, which is only the Core ML model `cohere-2-nano-coreml`: each request to it must name one. So the app does not ask it for the language, takes the first language of the person for this run, and stores nothing. The Electron app asks it with the first language, and stores for ever what comes back.
- A search for the voices can be cancelled.
- When a new search for the voices fails, the old voices and names stay. **Known fault of the Electron app (3.3.0):** it deletes the names of the person also then, so the person loses them. There is no issue for it yet (decided 2026-12-31 by the orchestrator, to keep the work on this migration).
- A meeting whose sound is not in its own folder `<data>/meetings/<id>` is not transcribed, because the work writes into that folder.
- When the voices cannot be saved, the texts stay without them, as in the Electron app. A new search then changes nothing, and the call says so (`false`): the new numbers and the end of the old names are one step in the database, so a name never goes to another person. After a fault that ends the run, `transcript.md` stays as it was.
- The hidden setting `meeting_asr_context` does nothing here. It is off in the Electron app and has no screen.

**ECC review of `6981f0bc`.** It found seven faults: the folder of another meeting, the language of the nano model, a piece after a cancel, a search for voices that outlived the app, a database fault that ended the run, a good `transcript.md` that an error replaced, and useless tries for a missing model. All are corrected, each with a test. A test that counted the processes of other tests now counts only its own.

**Not there yet:**

- Voices that the app knows from other meetings (`speaker-auto-id.ts`), the queue for several meetings, the live transcript, and the start of a transcription by itself after a recording.

**Real helper (2026-12-31, by hand).** The real `fluidaudio-diarize` with its models found the two voices in a sound that macOS made from text. **Not proven yet:** a real meeting, and a real speech model with a long meeting. That comes with the eval tool in 2A-4.

## 16. Phase 2A-3b Evidence: Words of Several Voices (2026-12-31)

A piece of sound can have two voices. The speech model hears it as a whole, so it keeps its context, and then the text is split where the voice changes. This needs the time of each word:

| Way | When |
|---|---|
| The words of the speech model | Cohere Transcribe 2 on MLX, and the Core ML models that have them |
| The aligner, Qwen3-ForcedAligner | All other models, also a cloud, when the aligner is on this Mac and knows the language of the meeting (11 languages) |
| The sound is cut where the voice changes | Else. This was the only way in 2A-3 |

**The main proof.** `the_same_parts_as_the_electron_app` gives 24 made meetings to the real job of the Electron server and to Rust, by turns with the aligner and with the words of the model. The rows, the voices, the turns and the `transcript.md` files are equal, with 50 parts of split texts. Some false words are missing or fail, and then the text stays whole. The times of the rows are left out.

**The aligner comes by itself**, as in the Electron app: the person is not asked, and it is not in the list of models. The first meeting starts the download (about 1.2 GB), and the next meetings use it. After a fault, the next meeting tries it again. It starts only when the voices were found and the speech model has no word times. The Electron app starts it before it knows about the voices.

**A dictation comes first.** The aligner takes the place of the local speech model, so it waits for a dictation before each piece. A cancel ends the split at once, also in the middle of a piece, and keeps the transcript, with one voice for each text that is not split. One piece has 10 seconds, as in the Electron app; after that its text stays whole. In both cases the process of the aligner ends too, except when another meeting uses it in that moment.

**The download belongs to the meetings that wanted it.** When the person cancels all of them, it ends too, and only the unfinished files of this app go away. When one of them came to its end, the download goes on for the next ones. The Electron app never ends it.

**One folder for the models, and no network when the person says so.** The downloads and the MLX worker take the folder from the same function. Before, the worker could find `HF_HUB_CACHE` in the environment and look in another folder. With `HF_HUB_OFFLINE=1`, the app downloads no model and says why.

**ECC review of `44455fd3`.** It found the time limit of five minutes for one piece, a cancel that waited for it, the download that stayed after a cancel, the missing offline switch, and the two ways to the model folder. All are corrected, each with a test.

**Real aligner (2026-12-31, by hand).** The shipped worker with a copy of the real model gave all 13 words of a synthetic English sentence their times in order, in 1.5 seconds with the start (`tests/real.rs`, `real_aligner`). **Not proven yet:** the real word times of Cohere, Portuguese, and a real meeting. That comes with the eval tool in 2A-4.

## 17. Phase 2A-4a Evidence: Rules, Prompts and Calls of Enhance and Summarize (2026-12-31)

2A-4 has three parts: **2A-4a** the rules, the prompts and the calls to the language models, **2A-4b** the workflow with its save points, **2A-4c** the eval tool. This is the first one. The app does not start it yet.

| Part | File |
|---|---|
| Which corrections, names, decisions, tasks, tags and titles count, and all prompts | `openstyle-meetings/src/enhance/` |
| The formats of the answers, with the same fault texts as zod | `openstyle-providers/src/format.rs`, `enhance/formats.rs` |
| The limits of a model, its thinking, and how it is told the format | `openstyle-providers/src/profile.rs` |
| The request for each provider, and what its answer is worth | `openstyle-providers/src/structured.rs` |
| The sending: order, time limit, cancel, second try, record | `openstyle-providers/src/{gateway,lanes,pool}.rs` |
| A question or an answer that does not fit | `enhance/route.rs` |
| `llm_runs`, `llm_run_steps`, `llm_calls`, `llm_call_links` | `openstyle-db/src/runs.rs` |

**The main proof.** `the_same_calls_as_the_electron_app` runs the real gateway of the Electron app with a false network (`tools/electron-db/calls.mjs`): 37 models of 9 providers, all formats, and random settings, limits and answers. The profile, the request, the record and the result are equal in 60,000 calls of four seeds. CI runs 6,000. The rules run on the same made texts in both apps, for example 31,500 prompts letter by letter, 12,000 questions that do not fit, and 1,500 writes of records with all rows compared. Faults that were put in by hand were found.

**What is different on purpose:**

- **Mistral Large 4.** The Electron app asks for the effort `low`, its SDK takes only `high` and `none`, and so no request goes out: Enhance and Summarize never work with this model. The request here has the word `low`. No real call was made.
- **Claude Opus 5.5 and Sonnet 5.5 after a refused format.** The Electron app then sends the format in the other way, but waits for the end of a tool, so no answer counts. Here it counts.
- **The record of a call to Groq** has the whole request, and not three values.
- **After a cancel, a local model stops at once** and starts again for the next use. The worker does not see that nobody waits, and it writes its answer to the end. With a real model the next question waited 38.7 seconds, and now 2.9 with the start. A dictation would have waited too. The same happens when the caller goes away without a cancel.

**The order of the calls.** One server of the person and one local model answer one question after the other, and a cloud two at once. A dictation is always the next. No meeting starts a call beside a dictation. But there are never more calls than places, and a call that runs is not cut off: when calls of meetings have all places, a dictation waits for the first one that ends, as in the Electron app. A meeting also waits until no dictation runs. The dictation now uses the same place, so both share one local model.

**Several local models.** They stay as long as the memory has room, by the same numbers as in the Electron app. The one that nobody used for the longest time goes first. The model of the dictation is never taken away: the chosen one always stays, and a running dictation keeps its own model from its start to its text, also when the person chooses another one meanwhile. Before, the native app had one place, and a second model would have pushed out the one of the dictation.

**Network.** With a cloud model, the app reads the limits of the models from `models.dev`, as the Electron app does: at most once in six hours, with no key and without the name of the model. When it does not answer, the app waits five minutes before the next try and uses the older answer, if there is one. With `HF_HUB_OFFLINE` it asks nobody, and with local models too. This request follows no redirect. A download of a model follows one only to a public address with TLS. The app reads at most 16 MB of an answer and 8 MB of a file list, and never more of a file than its list says.

**Secrets.** `openstyle-model/src/secrets.rs` takes keys, tokens and passwords out of each text of a server before it goes into a fault, the history, or the records `llm_runs`, `llm_run_steps` and `llm_calls`: headers, fields of JSON, parts of an address, and the known forms of keys. The settings, the questions, the formats and the answers in these records lose them too, and JSON stays JSON. A text without a secret stays letter by letter. When an answer lost a part, a run that goes on asks that question again, so that the mark `[key]` never gets into a transcript.

**Real model (2026-12-31, by hand).** The shipped worker with SenseNova Loop 9B from the catalog, without network and with a made meeting of three lines, put "Kubernetes" for "cooper netties" and changed nothing else, found the decision with its quote and the task with owner and date, and wrote a title (`tests/real.rs`, `real_questions`). **Not proven yet:** a real cloud, a real llama.cpp, the quality with a real meeting. The last one comes with the eval tool in 2A-4c.

## 18. Phase 2A-4b Evidence: Enhance and Summarize as One Run (2026-12-31)

`OpenstyleCore` has `enhance_meeting`, `summarize_meeting`, `resume_meeting` and `meeting_notes`. `meeting_job` also shows the step of a run, and `cancel_meeting_job` ends it. No screen uses them yet: that is phase 2B.

| Part | File |
|---|---|
| The steps of a run: read, correct, names, check, summary, save, tags, title | `openstyle-core/src/enhance.rs` |
| What a run has done, how it ends, and the fingerprint of what it read | `openstyle-meetings/src/enhance/state.rs` |
| The results, the tags and the save points | `openstyle-db/src/enhance.rs` |

**The main proof.** `the_same_runs_as_the_electron_app` gives made meetings to the real workflow of the Electron server and to Rust. Both ask the same false model, which also gives wrong, cut and missing answers. With 72 meetings and 108 runs, all rows are equal: 2,880 texts, 1,131 questions with their prompts and answers, 1,212 steps, 2,640 links, the suggested names, the summaries with their versions, the tags, the titles and the states of the runs. The files `transcript.md` and `transcript-enhanced.md` are equal too. CI runs 24 meetings. Times, ids of rows and the order of steps that run side by side are left out. Faults that were put in by hand were found.

**Save points.** After each step, and after each piece of the transcript, the state of the run is one row in `llm_checkpoints`, with its own name (`openstyle-native`) and a version. An end of the app in the middle leaves the run open. The next start goes on by itself one time, after the server of the person answers; after that the person decides. The result is the same as without the break, and at most the one question that was in the middle goes out again (`the_end_of_the_app_in_the_middle`). A summary that was written just before the break is not written twice. An interrupted run stays reachable when the person starts another kind of run in the meantime: `meeting_notes` says `can_go_on`, and `resume_meeting` goes on with it. A new run of the same kind takes its place, as in the Electron app.

**The end of a run is one transaction:** its state, its open steps, the mark of the meeting and its save point change together or not at all. When that write fails, the next start of the app goes on from the save point.

**From the transcription to the automatic Enhance, the meeting keeps its place**, so a cancel always reaches the work (`a_cancel_between_transcription_and_enhance`).

**No secret in a save point:** the fault texts and the finish reason of a provider lose their keys before they get into it. The words of the meeting stay as they are, because the run writes them back.

**A save point of the Electron app (LangGraph) is never read.** Such a run ends with `graph_changed` and the text "The app changed since this run started. Start again.". Its save point goes away, as in the Electron app after an update. All results that it wrote stay, and a new run works (`a_save_point_of_the_electron_app`). The same happens with a save point of another version, or a damaged one: another type of value, no texts, or pieces that are not there (`a_damaged_save_point`).

**A cancel** ends the question at once and saves the pieces that are done. The Electron app waits up to 30 seconds for the question in the middle.

**Not here yet**, because they need the search or later phases:

- The memory of the folder: the Electron app gives short parts of earlier meetings of the same folder to the questions, when the search is on. Here a run has only the name and the description of the folder, and the names of its regular guests.
- After a summary, the Electron app also renews the search index, the state of the folder and the notes about persons.
- The record of a run has no trace for MLflow.

**A real meeting with real models:** see section 19.

## 19. Phase 2A-4c Evidence: Rust against Electron 3.3.0 on Real Meetings (2027-01-01)

`apps/mac/tools/eval-cli` answers the requests of the private eval tools (`pnpm meeting:eval`) with the Rust core, in the place of the Electron server. So both engines run through the same scripts, the same copies of the data, the same models and the same checks. `scripts/meeting-v2/eval/native-parity.mjs` then compares the two databases and prints only numbers. The procedure is in the skill `meeting-eval`.

**Result: no difference.** Nine recorded meetings of the owner, 7 in English and 2 in Portuguese, with Qwen3 ASR 1.7B, the diarizer, and a local language model:

| | Equal |
|---|---|
| Transcribed words | 48,579, with 0 changed, added or lost |
| Pieces with their times and speakers, and the turns of the voices | all |
| Questions to the language model, their settings and their answers | 251 of 251 |
| Corrected texts, suggested names, summaries, tags | all |

| Runs | Meetings | Language model |
|---|---|---|
| Transcription, Enhance and Summarize | 9 | Gemma 4 E2B |
| Long summary in parts (budget 1,600 tokens) | 2 | Gemma 4 E2B |
| Enhance and Summarize | 2 | Gemma 4 E4B |

These runs had temperature 0. With the normal settings, two runs of each engine on two meetings were equal too. All runs used the code from before the corrections of the ECC reviews; after them, the two reference meetings were compared again and were equal. The automatic checks of the eval find the same few faults in both engines, and no new one in Rust. Small differences that were put in by hand were found.

**Speed: the same.** One meeting of 71 minutes (422 pieces), three times with each engine in turns, on a Mac (M5 Max) that did nothing else. The eval looks every two seconds.

| | Electron | Rust |
|---|---|---|
| Transcription | 141, 147 and 153 s | 144, 148 and 148 s |
| Enhance and Summarize | 115, 113 and 115 s | 111, 113 and 115 s |

The models take almost all of this time. The worker of the language model needed about 4.5 GB at most with both (Gemma 4 E2B).

**Privacy.** The tool refuses the data folder of the app, stored keys, own servers, and each model that is not on this Mac, also one that a setting gives to a single task. It has no network of its own accord: no download and no question to `models.dev` (`Programs.offline`). It never changes or deletes a file that is there already. The eval works on copies, without network, and nothing of a meeting is in git.

**Not proven:** the scores against the answers of the owner (the folder with them was not there), a cloud, and the memory of a folder, which needs the search.

## 20. Phase 2B-1 Evidence: The Functions for the Meeting Screens (2027-01-01)

Phase 2B has four parts: **2B-1** the functions that the screens need and the core did not have, **2B-2** recording, list and folders, **2B-3** one meeting, **2B-4** import, calendar, the page with the model calls, and the helpers in the app. Ask, the search, the overview of a folder and the persons are phase 3. This part has no screen.

| Functions | File |
|---|---|
| Folders, tags, title, context, event, older summaries | `openstyle-db/src/library.rs`, `openstyle-core/src/library.rs` |
| The runs and calls of the language models | `openstyle-db/src/record.rs` |
| A new title on request | `openstyle-core/src/enhance.rs` |
| Delete a meeting, the sound files for the player | `openstyle-core/src/library.rs` |
| The transcription starts after a recording | `openstyle-core/src/{meetings,transcripts}.rs` |

**The main proof.** The same random actions go to Rust and to the routes of the Electron server: create, rename, color, move and delete folders, move meetings, set tags, titles, context and events. After 23,400 requests of three series, 7,903 of them refused, each answer, each list and all rows are equal (`the_same_changes_as_the_electron_app`; CI runs 780). The record of the calls is equal for 601 runs and 5,745 calls with partly damaged data (`the_same_record_as_the_electron_app`). A new title writes the same rows as the Electron app. Faults that were put in by hand were found.

**The color of a folder.** The database knows eight names, and the app shows fewer colors. A new name, a description or a move never writes the color. Only `color_meeting_folder` does, after the person chose one.

**What is different on purpose:**

- **Delete** first ends the work on the meeting and waits for it, then deletes the sound, and then the rows. When the sound cannot go, the meeting stays in the list and says so. The Electron app deletes the rows in any case, and then a sound can stay that nobody sees. The same is true when the folder of the meeting, or a file in it, is a link: the app touches nothing there, and the meeting stays in the list until the link is gone. When the sound went away after the time of the setting, the text that is still in the folder goes too.
- **A delete and a start never cross.** Transcription, retry and speakers first take the place of the meeting and only then look at it. So a delete either ends them, or they find no meeting.
- **A meeting that is recorded now cannot be deleted.**
- **After a recording**, the transcription starts only when there is a voice model. In the Electron app it starts always, and then it fails.
- **The player** gets the files and not short pieces of sound.

**Before, the list had another order** than in the Electron app: by the start of the meeting. Now it is the time when the meeting came into the app, so an import of an old sound is at the top.

**Not here:**

- The work on many meetings at once (`/meetings/batch`, for example to transcribe all of a folder). The Electron app has it in the page of a folder. It comes in phase 2B-3.
- The changes that only other programs ask for: `PUT` of a summary, of guests and of corrected texts. They come with the MCP server of phase 3.

## 21. Phase 2B-2 Evidence: Recording, List and Folders (2027-01-01)

The first screens of the meetings, with `OpenstyleDesignSystem` 1.5.1. The order of things is that of the Electron app 3.3.0: the recorder and the folders at the left, and what is open at the right. In a narrow window there is one column with a way back.

| What | File in `app/Sources` |
|---|---|
| The recording: start, pause, resume, stop, devices, faults | `Meetings/MeetingFlow.swift` |
| Folders, lists of meetings, names, moves, deletes | `Meetings/MeetingsModel.swift` |
| The page, the page of a folder, the forms | `Meetings/MeetingsView.swift` |
| Meeting Capsule and Voice Pill in one panel | `Shell/PillPanel.swift` |
| The recording in the menu bar | `Screens/TrayView.swift` |

`MeetingsTests` presses the controls through the accessibility tree. The recorder is a false program, so no microphone opens. Each state has a light and a dark picture, and the pages and forms also one in the smallest window (760 x 480).

- **Coral only while the recording runs,** also in the icon of the menu bar. A pause is amber, and the levels go away. When the microphone is gone and the sound of the Mac still comes, it stays coral with a warning, and the microphone has no level.
- **One panel for both.** A dictation can come and go while a meeting is recorded. The panel stays until both had their last motion.
- **Other devices** than in the last meeting need a yes. A cancel records nothing.
- **Names:** the field has the focus at once. A refused name stays in the field with the reason. The field is in the list, so its folder opens and the list scrolls to it. In a small window the list comes for this time, and then what was open.
- **Colors:** a rename, a description or a move never writes the color of a folder, and neither does a click on the color that shows already.
- **Delete** always asks first. Only an empty folder can go.
- **A start that fails** says what to do. The code of the recorder is only in the log. When the person says no to the question of macOS, the page shows the button for the settings.
- **At the end of the app**, the clock of the recording and the watch of the jobs stop before the core.
- **Many meetings:** the list takes 200 of a folder at once and "Show more" brings the next ones. With 1,206 meetings on the Mac of the development: 2 ms to read the first 200, 10 ms to read 1,201, and at most 18 ms for one step of a scroll.

**Different from the Electron app:** "Move to…" is a form with a search and not a menu in a menu, and the description is a form over the window.

**Not proven:** a real recording, a drag with the mouse (the tests call the drop itself), and the wake of the Mac. The app bundle has no recorder yet: the helpers come in phase 2B-4.

**Not here:** the search and the overview of a folder (phase 3); the transcript, the summary and the work on a whole folder (2B-3); import, calendar and the settings of the meetings (2B-4).

## 22. Phase 2B-3 Evidence: One Meeting, and the Same Work on Many (2027-01-01)

The page of a meeting, with `OpenstyleDesignSystem` 1.5.4.

| What | File in `app/Sources` |
|---|---|
| The transcript: a table of AppKit with TextKit 1 | `HotPath/TranscriptTable.swift` |
| The state of the page: sound, speakers, tags, work | `Meetings/MeetingPageModel.swift` |
| The views, the editors and the forms | `Meetings/MeetingScreen.swift` |
| Both tracks at the same time, also faster | `System/SoundPlayer.swift` |
| The work on a folder or on chosen meetings | `Meetings/MeetingsView.swift`, `openstyle-core/src/batch.rs` |

- **The long transcript:** the table makes only the rows in sight. With 2,000 turns on the Mac of the development: about 1 ms for a step of a scroll, 2 ms at most in 200 steps, and 0.16 s for the first picture. A row is as high as `OSTranscriptRow` (at most half a point more or less for each line).
- **The head goes away with the text, the bar with the tabs stays at the top, and the player at the bottom.** In the smallest window the text has at least half of the height. VoiceOver goes through the rows to the name, the time and the text.
- **Sound:** a click on a time plays from there, and only the turn that is heard is marked. Another page stops the sound.
- **Speakers:** the editor at a name has the focus at once and closes when the row goes out of sight. While it is open, no turn is marked. "The same person as" can be undone.
- **What takes something away asks first:** a new transcript, and a new search for the speakers when there are names.
- **Many meetings:** one after the other, in Rust, so it goes on without the page. It is only in memory. A folder leaves out what is done; what the person chose runs again. The rule of what is left is that of the Electron app: equal for 400 random meetings (`what_is_left_to_do_as_in_the_electron_app`).
- **The batch holds what it started:** the exact job and run. A later run of the same meeting does not count for it, and a cancel does not reach it. A batch of transcriptions ends with the transcriptions: Enhance, which can follow by itself, goes on and is not cancelled.
- **Titles for many meetings** are only for a meeting without one, also when the person chose it. A model that refuses is a failure with its reason.
- **The keyboard:** Tab goes in, through each name and time, and out again. AppKit alone stays in the first row. A click takes no focus. Behind a modal nothing takes the focus.
- **The place of the text:** each scroll stays, also one of VoiceOver. Only the layout of AppKit before the first scroll goes back to the start.
- **The sound** pauses when the person leaves Meetings and when a recording starts.
- **A queued job** says so: none of its questions runs, and one stands in line for the model.
- **A summary from an older version** is only a text, without the fields. It shows too.

**Different from the Electron app:** the sound plays on after a turn and does not stop at its end; the primary button asks for Enhance only when the meeting was never enhanced; titles for many meetings wait for their place like all other work.

**Not proven:** real sound through the speaker (the tests open two files and read their length), and the real cloud.

**Not here:** the page with the model calls, import, calendar and the settings of the meetings (2B-4); Ask, search, the overview of a folder and the persons (phase 3).

**CI:** the Rust build cache comes from `main` (`cache-warm.yml`), and a pull request only restores it.

## 23. Phase 2B-4 Evidence: Import, Calendar, Model Calls, Settings, and the Programs in the App (2027-01-01)

With `OpenstyleDesignSystem` 1.5.5.

| What | File in `app/Sources` |
|---|---|
| Import of a file, and the event of the calendar | `Meetings/MeetingImport.swift` |
| The calls of the models (advanced mode) | `Meetings/InspectorModel.swift`, `Meetings/InspectorView.swift` |
| The settings of the meetings | `Screens/SettingsModel.swift`, `Screens/SettingsView.swift` |
| The keyboard of the transcript | `HotPath/TranscriptTable.swift` |
| Where the programs are in the app | `System/Programs.swift`, `app/project.yml`, `scripts/programs` |

- **The programs are in the app:** `macos-meeting-capture`, `macos-calendar`, `fluidaudio-diarize` with its models, and `ffmpeg` (only the LGPL parts). Each has the signature and the Hardened Runtime of the app. The recorder and the calendar also have their two rights. The release build is 74 MB. `scripts/programs` makes the large ones with the scripts of the Electron app, or takes them from their cache. A release without them, or with an empty model, stops; a debug build works without them and says so. `scripts/signature` looks at the app and each program in it after each build and each run of the tests: the Team `XQV5VD8YW3`, Developer ID and the Hardened Runtime, or ad hoc with `ADHOC=1`, and that each program has exactly the rights that it needs: the microphone for the recorder, the calendar for the calendar, both for the app, and none for all others. `scripts/checks` proves with faults on purpose that these checks find them.
- **By hand, with artificial voices:** the signed `ffmpeg` read an m4a file, and the signed `fluidaudio-diarize` found both voices in their four turns.
- **Import:** a button, or a file that falls on the list. One at a time. It goes into the open folder, and its transcription starts. Its page opens only when the person still waits for it: after a change of the page, or with an open form, all stays as it is. Its time is that of the file, or of the event.
- **A cancel of an import leaves nothing.** Swift cannot cancel a call of Rust, so each import gets a `Cancel` of its own, as a dictation does. It keeps its state, so a cancel before the first step counts too. The core waits for the end of `ffmpeg` or of the copy before it deletes the folder, and a cancel comes before the row in the database or after it, never between. A plain WAV file is copied in parts of 1 MB, so the cancel and the end of the app stop it.
- **Calendar:** off until the person turns it on and macOS says yes. It only reads. An import asks which event it is; the one with a title like the file comes first, and nothing is chosen for the person. A meeting can get an event later, from its own day and not only from today. Only an `http` or `https` link with a host opens, because others can write into the calendar. A calendar that cannot be read, a missing permission and a day without events are three different answers.
- **Model calls:** runs, steps and calls, with the question, the answer, the parameters and what became of them. Secrets are hidden when a call is saved (`crates/openstyle-db/tests/runs.rs`).
- **Settings:** name, calendar, speakers, Enhance by itself, titles, longest recording, and the time that the sound stays. A shorter time asks first.
- **The keyboard:** the transcript is one stop for Tab. The arrows go from turn to turn and between the name and the time, Home and End to the ends, and Space or Return presses.

**Different from the Electron app**
- From a corrected turn there is no direct way to its call. The call shows all turns that it changed. The design keeper does not want a symbol in each turn.
- The settings of the meetings are in Settings, and not in small panels on the page of the meetings.

**Found and corrected:** after the window went from two columns to one and back while a form was open, the next form sometimes came without the cursor (5 of 70 openings). The forms of the app ask for it again now (0 of 105).

**Found in the Electron app, and not corrected there:** `MeetingRecorder.writeJournal()` writes `sync.json` from several places without waiting, so two writes can overlap and damage the file. Then the repair of a track of the Mac has no journal. This was read in the code after one failed test of the CI, and not reproduced. The native recorder does not have it: one owner writes, one write after the other, and a complete new file takes the place of the old one (`tracks::write_journal`). The new file is on the disk before that, and its name after it. A fault of this file goes to the log and never ends a recording: the sound counts more, and the tracks are complete without it.

**At the end of the app:** `AppModel.stop()` closes each model. The settings, the vocabulary and the cleanup save first what the person typed (a name, a term, an own prompt), and then they let the core go. This order is on purpose. After it, no model calls the core (`testTheOtherPagesAfterTheEnd`, `testNoCallToTheCoreAfterTheEnd`).

**Found by the CI on macOS 15, and corrected:** after a person made one folder, the field for the next one had the old name in it. Each field for a name has an identity of its own now. macOS 27 does not show the fault, so only the CI can prove the correction (`testEachNameStartsNew`, `testThePersonCanTypeAtOnce`). That SwiftUI kept the state of the old row is the probable cause, and not a proven one.

**Tests on a Mac of the development:** run `scripts/screens` from a folder outside `~/Documents`. Inside it, each failed check needed more than a minute, because the test app waited to open files of its own build.

**Not here (phase 3):** earlier meetings of the folder for the summary, the live transcript, Ask, and the settings of these.

**Not proven:** a real recording with its permissions, a real calendar, and a file that a person drags with the mouse. The tests use false programs and call the same functions.

## 24. Phase 3-1 Evidence: The Search in the Meetings (2027-01-01)

With `OpenstyleDesignSystem` 1.5.6.

| What | File |
|---|---|
| Cuts the texts into pieces, and the words of a question | `crates/openstyle-search` |
| The rows, the words (FTS5) and the vectors (`vec0`) | `crates/openstyle-db/src/index.rs` |
| The two models, each in its own program and at one commit | `crates/openstyle-providers/src/finder.rs` |
| The question, and the task that keeps the index fresh | `crates/openstyle-core/src/search.rs` |
| The field, the results, and the place in the meeting | `app/Sources/Meetings/MeetingSearch.swift` |
| The model in Models | `app/Sources/Screens/ModelsView.swift` |

**Gate: no difference.** The corpus and the 147 searches of the old chat eval come from the history of git (`5f1a5103~1`, `tools/electron-db/chat-corpus.mjs`): 30 made meetings with 2,689 texts. Both engines made their index and answered with the real models. Each search ran in three ways, and each gave ten places:

| Way | Equal | The right place is first | It is in the first ten |
|---|---|---|---|
| Only the meaning (the search page) | 147 of 147 | 42 | 85 |
| And the words | 147 of 147 | 32 | 101 |
| And the second model, for Ask | 147 of 147 | 58 | 128 |

The places, their order and their scores are the same. The index has the same rows, and the Electron code finds nothing to do in an index that Rust made. So the index of a person can stay after the move. `tests/fake-providers/tests/search.rs` does the same in each run of the tests with false models, also with folders, tags, times and left out meetings.

- **The same cuts:** the Electron app cuts long texts with the rules of ICU. `icu_segmenter` gives the same sentences as ICU 74 (Electron 39) and ICU 79 in 4,000 made texts of 8 languages. Words differ in Japanese and Chinese, but they count only inside one sentence of more than 400 tokens. Such a meeting gets a new index by itself.
- **The index:** one task, one meeting at a time, the newest first. It waits for a dictation and for the work on meetings. Only a new text goes to the model. All rows of a meeting change at once. A move takes the vectors along at once.
- **Different from the Electron app:** it looks at all texts again every five minutes and not one meeting each second, because each change inside the app tells it directly.
- **Speed** (M5 Max): the model starts in 1.5 s, the index of the 30 meetings needs 2.0 s, and a search 9 ms. With the second model, 30 texts need about 0.6 s.
- **The page:** the field is above the list, for all meetings or for the open folder. A click on a result opens the meeting at the text with the most words of the question, and marks it. Words that say nothing, for example "the", are not marked.
- **With design system 1.5.6**, a field for a name has the cursor also after the window changed its size (`testTheCursorAfterAChangeOfTheWindow`).
- **The model:** one row in Models. One click loads it, and then it is in use. The second model has no row: it comes with Ask in phase 3-4.

- **The memory:** both models are in the pool of the language models (`Pool::help`). An idle one goes first, and a language model waits only for the end of its short work, so a dictation always gets its place. When the model of the dictation needs all of it, the search says so, and the index waits. In the Electron app they are not in its pool.
- **The cache of the shared worker:** `mlx_asr_server.py` did not empty the cache of MLX after an answer of the embedding model. During the index of 30 meetings it grew to 7.7 GB here and to 6.4 GB in the Electron app, and to 14 GB in a test with 40 requests. Now it empties it, in both apps (`mx.clear_cache()`): the peaks are 1.7 GB and 2.2 GB, and the vectors are the same. The pool counts 2.3 GiB.
- **After the last try** of a meeting that failed, only another text brings it back, also when another program wrote it.
- **The end of the app:** a search stops, and no program starts again (`nothing_after_the_end`).
- **Only one mark:** while the sound plays, its turn is marked, and the place of the search is not.

**Not proven:** real meetings of a person, and the time of a first index for hundreds of meetings.

## 25. Phase 3-2 Evidence: What a Folder Says (2027-01-01)

With `OpenstyleDesignSystem` 1.5.7.

| What | File |
|---|---|
| Equal items of many summaries become one, and the input of the model | `crates/openstyle-meetings/src/overview.rs` |
| The prompts, the parts of a long folder, the cleaning of the answers | `crates/openstyle-meetings/src/standing.rs` |
| What a summary reads of earlier meetings | `crates/openstyle-meetings/src/memory.rs` |
| The overview, done tasks and hidden items | `crates/openstyle-core/src/overview.rs`, `crates/openstyle-db/src/overview.rs` |
| The run of a folder, by the person or by itself | `crates/openstyle-core/src/enhance/folder.rs` |
| The page | `app/Sources/Meetings/FolderOverview.swift` |

**Gate: no difference.** All data is fictional.

| Compared with the Electron code | Result |
|---|---|
| The rules, on made summaries (`openstyle-meetings/tests/overview.rs`) | all equal |
| The overview of made folders: new, after marks, after a model wrote | equal |
| 115 questions to a false model, 47 of them about a part of a long folder | the same messages, schemas, rows and faults |
| What a summary reads of earlier meetings, in a real run with a false model | the same places and words |
| Gemma 4 E2B on the 4 folders of the old chat eval (`real_texts`, by hand) | 8 of 8 questions and 8 of 8 answers are the same |

- **By itself:** 4 seconds after a new summary or a move of meetings with a summary, a model writes again about the folder and the one around it. Without a change it does not ask.
- **Different from the Electron app:** the page does not show the names that only the model knows ("[M5, M7]"), the work has a Cancel, and a decision or question that went away can come back with Undo. Each text is read only once for the comparison of items: 300 meetings needed 36 seconds before that, and now less than 0.1.
- **The page:** two tabs, Overview and Meetings. The overview comes first as soon as one meeting has a summary, and nothing shows before the first answer says so. Undo comes in the place of the row that went away, and a fault below the row where the person did something. What is open stays open when the window changes its size.
- **The description:** "Suggest" writes into the form, and only Save keeps it. When the form closes, the model stops. A second suggestion for the same folder takes the place of the first one.
- **Between folders:** a stopped run of a meeting goes on only when the meeting, and the earlier meetings that it read, are still in the same folder. Else it ends with `folder_changed`, and the person starts it again. The Electron app goes on with the texts of the old folder.
- **A folder that goes away while a model writes:** the run ends with a fault, and nothing is saved.
- **Not here:** the open items of Ask come with phases 3-4 and 3-5.

**Not proven:** real folders of a person, and the quality of the texts beyond the 4 fictional folders.

## 26. Phase 3-3 Evidence: The People and Their Voices (2027-01-01)

With `OpenstyleDesignSystem` 1.5.7.

| What | File |
|---|---|
| Which voice belongs to which person, groups of unknown voices, pairs that sound alike | `crates/openstyle-meetings/src/voices.rs` |
| The prompt of a profile and the cleaning of the answer | `crates/openstyle-meetings/src/dossier.rs` |
| The rows, and the actions of the person | `crates/openstyle-db/src/people.rs`, `crates/openstyle-core/src/people.rs` |
| A sample of a voice, and the look through older meetings | `crates/openstyle-core/src/people/voice.rs` |
| The run of a profile. It shares its runner with the folders | `crates/openstyle-core/src/enhance/person.rs`, `folder.rs` |
| The page | `app/Sources/People/`, `app/Sources/System/SamplePlayer.swift` |

**Gate: no difference.** All data is fictional, and all voices are made numbers.

| Compared with the Electron code | Result |
|---|---|
| The rules (`openstyle-meetings/tests/voices.rs`) | 9,600 cases equal |
| 576 random actions of 14 kinds in 12 libraries: all tables, the list and each person after each round | equal |
| Transcripts with voices, the persons found in another meeting, and the look through older meetings | the same rows |
| 200 samples of voices | the same bytes |
| 31 profiles from a false model, with hidden and changed items | the same rows |
| Gemma 4 E2B on 6 persons of the old chat eval (`real_profiles`, by hand) | 6 of 6 profiles are the same |

- **Private:** what the app learns about a voice (its numbers) and the samples stay on this Mac. No model and no cloud gets them. A profile is different: the names, the summaries and some texts of the meetings go to the AI model that the person chose, also when that one is in a cloud. A sample plays from memory, and no file is written.
- **Learning:** a name that the person gives to a voice, also in the transcript, teaches the app this voice. A new transcript then looks for the known persons. Only a sure match gives a name by itself. Else the app asks, and it never changes a name that the person gave.
- **The page:** the persons at the left, and one person or "To check" at the right. "To check" has the questions, the voices without a name in several meetings, and the persons who sound alike. What the app says about an action shows at its row, and a read of the page does not take it away. An item of a profile that the person hides has "Undo" in its place.
- **Different from the Electron app:** a merge keeps "This is me". After a rename, the old name stays as another name, so the person keeps the meetings. The Electron app shows "0 meetings" then. After a new transcript, "This is no voice" and "Not this person" of the old one go away, because the numbers of the voices are new: the Electron app keeps them, and then they hit another voice. A faulty answer of the model is asked again. A profile can be cancelled while a model writes. Notes are saved when the person goes to another page. "Forget all voices" asks in a dialog.
- **Different on purpose, because the Electron app has a fault:**
  - Two persons never have the same name, also not as another name (`speaker-auto-id.ts:864`). "Ana" finds the person "Ana Souza" who has "Ana" as another name, and makes no second one. A rename or another name that somebody has is refused.
  - When the diarizer hears nobody, or does not work in a new transcript, the numbers, the noise marks and the refusals of the old voices go away (`speaker-auto-id.ts:130`).
  - Without a meeting that says something, a new profile takes the old text away. The own notes and the hidden items stay (`person-dossier.ts:613`).
  - A merge keeps the own notes of both persons. The profile of the other one goes away.
  - A name that the person gives while a new transcript comes wins over the old one.
  - A person who goes away while a model writes: the run fails, and nothing is saved.
  - A cancel of the look through older meetings also stops its last part, and takes that part back.
- **Files and numbers that are not ours:** a track opens only with 8 to 192 kHz, one cut has 64 MB at the most, a whole track is 25 hours at the most and takes memory only once, and a file with a second name, a link or a pipe is no track. The page says that a sound is there only for the folder of a meeting of this app. A voice has 4,096 finite numbers at the most. A database with a broken foreign key does not open.
- **Keys:** each page has its own one: ⌘1 Home, ⌘2 Dictations, ⌘3 Meetings, ⌘5 People, ⌘7 Vocabulary, ⌘8 Cleanup, ⌘9 Models, and ⌘, Settings. ⌘4 is for Ask (phase 3-4), and ⌘6 is free.
- **Not here:** "Ask about this person" comes with phase 3-4.

**Not proven:** real voices, and the real helper for the voices together with this page.

## 27. Phase 3-4a Evidence: Ask, the Engine and the Page (2027-01-02)

With `OpenstyleDesignSystem` 1.5.9. The small window with its own shortcut is phase 3-4b.

| What | File |
|---|---|
| The prompt, the sources, the dates, the changes that Ask can propose, the five tools | `crates/openstyle-ask/` |
| A conversation with a model, word by word and with tools, for each provider | `crates/openstyle-providers/src/talk.rs`, `gateway.rs` |
| The rows of the conversations | `crates/openstyle-db/src/threads.rs`, `ask.rs` |
| What the model reads, its tools, the answers and the changes | `crates/openstyle-core/src/ask/` |
| The page | `app/Sources/Ask/` |

**Gate: no difference that is not on purpose.** All data is fictional.

| Compared with the Electron code | Result |
|---|---|
| The rules: 6,000 questions, 4,000 cuts, 4,000 streams | equal |
| What the model reads: 288 questions in 4 states of the database | equal |
| The tools: 240 questions in 3 states. 25 have a time, which the word search of the Electron app forgets | equal |
| The changes: all proposals and all rows after 140 questions | equal |
| 1,260 conversations with the AI SDK: 1,717 requests | equal |
| Whole answers from a false model: the requests, the messages, the sources, the records | equal |
| **The 190 questions of the old chat eval with Gemma 4 E2B, the search and its second model at temperature 0** (`real_answers`, by hand) | 190 of 190 with the same words to the model, 188 with the same answer |

In the 2 other questions, Gemma gives an empty answer. The Electron app saves it, and this app says it as a fault.

- **The page:** the conversations at the left, one for each scope: all meetings, a folder, or a meeting. The answer comes word by word. "Stop" keeps what is there. An answer goes on when the person goes to another page. The page is also in the menus of a meeting, a folder and a person, and its key is ⌘4.
- **Sources:** a click on a mark opens the place in the meeting, without a popover. The sources show below the answer with a button. A meeting that is gone is no way any more. Their order is that of their first mark in the text, from the first word to the saved answer, so the number on a mark and on its card never changes.
- **Delete in the middle:** to delete a conversation, its meeting or its folder stops an answer that still comes, and nobody gets it. The page goes on without it.
- **A model on this Mac** ends with a stop or a delete: it would write its answer to the end. The next question starts it again. After a complete answer it stays.
- **A cut answer:** a stream that ends in the middle of an event is not complete, and the page says so. No part of a block for the app stays in the saved text.
- **The scope is what it is now:** each new question reads only the meetings that are in the folder now. A proposal that waited looks at the folder again before the change, also with "Always". Old answers keep their sources, and they open as long as the meeting is there: this app has one person on one Mac, and a move to another folder hides nothing from that person.
- **Changes:** Ask can rename a meeting, change its tags, move it, name or join speakers, and mark a task as done. Each one waits for a yes. "Always in <folder>" first asks, and then Ask does it at once in this folder and the ones in it. Settings has the way back. By itself, Ask only changes meetings that are in such a folder now, and it moves them only to such a folder. A folder that is gone allows nothing. The answer is saved before its changes: when that fails, nothing changes, and the next try makes them once. The name and the join of a voice are one change. A meeting with a running job does not change.
- **Private:** the model that the person chose gets the texts of the scope, also when it is in a cloud. It never gets a voice. A tool reads only in the scope.
- **Delete:** the questions before it say that the conversations about a meeting or a folder go away too.
- **In a narrow window** the way to the list of conversations stays above the answer. An example, or a question from another page, never takes the place of what the person wrote.
- **Limits:** an answer has 256 KB at the most, a step 8 calls of tools, a change 50 meetings or tags, and a stream 64 MB. What the model reads fits its budget, also when the first part alone is longer. The schemas that the model reads stay those of the Electron app: the app checks the limits itself.
- **Different from the Electron app, on purpose:**
  - The page always shows, because nothing runs before a question. The switch `meeting_chat_enabled` is only for the small window of phase 3-4b.
  - The word search also looks at the dates.
  - An empty answer is a fault. An answer that the model or the time cuts stays, and the page says so.
  - The same question again after a fault is not a second question.
  - When the model only used tools, it gets one more request without them.
  - The first answer of a conversation stays known to Gemma at Google.
  - A folder has 60 characters at the most, a speaker 80, and more than 20 tags are refused.
  - To join two voices keeps their name.
  - A block for the app without its end is not in the answer. The Electron app shows it.
  - A part of a transcript without its time counts as 0.
  - A change that names a meeting that nobody knows, or one that does not fit to its task or voice, is an error. The Electron app forgets the name.
  - A model that got no tools can still write a call. Nothing runs then.
- **Not here:** the window over other apps (3-4b), and the open items of the MCP server (3-5).

**Not proven:** a conversation with a real cloud.

## 28. Phase 3-4b Evidence: Ask from Any App (2027-01-02)

With `OpenstyleDesignSystem` 1.5.9.

| What | File |
|---|---|
| The rules of the shortcut | `crates/openstyle-core/src/keys.rs`, `lib.rs` (`ask_hotkey`) |
| The small window, and the wait of a dictation | `app/Sources/Ask/AskBubble.swift` |
| The keys of both, and what is in sight | `app/Sources/App/AppModel.swift` |

- **The shortcut:** Control, Option and K, or another one with a modifier and a key. It is off until the person turns on "Ask from any app" in Settings. The switch is the one of the Electron app (`meeting_chat_enabled`), so who had it on has it on. Here it is only for this window, and the page always shows. A dictation with the same keys goes first, and Settings says so. Settings also says when the shortcut needs the permission Accessibility, with the way to it.
- **The wait:** the shortcut of a dictation can be the start of this one: Control and Option come before K. Only then, and only while the window is on and its shortcut works, a dictation waits 150 ms for the last key. The end of a dictation never waits. A short tap is what it was. A dictation that runs keeps its keys.
- **The window:** it looks at the open meeting or folder, else at all meetings. It starts a new conversation, but an answer that still comes, or that ended while the window was closed, is there first, with its own scope. The next time after the person saw it, or after the page took it, there is a new one. It shows the last question with its answer, the sources and the changes. One button asks the same question one step wider: the folder, the folder around it, all meetings. A change has only "Do it" and "No" there, because "Always in <folder>" asks first and needs the page. "Open in Ask" goes on with the same conversation on the page. What the person wrote on the page stays, and then the words of the small window stay there too. Without a meeting, the window says that Ask needs one. The other app stays in front. An answer goes on when the window closes.
- **Compared with the Electron code:** which accelerators are good, which ones have a key, and which one comes before which: equal for all pairs of 28 names (`keys.mjs`).
- **Different from the Electron app, on purpose:** the same keys close the window again. Words that did not go are still there the next time. In the mode "Toggle", the end of a dictation does not wait. "Ask in <folder>" is a new conversation there.

**Not proven:** real keys, and the window over a real app in full screen. Both need the person at the Mac.

## 29. Phase 3-5a Evidence: The MCP Server for Agents (2027-01-02)

Other AI apps of the person (Claude Code, pi, Codex) read and change the data of the open app with 50 tools. The screens for it, with the switch and the setup, are phase 3-5b.

| What | File |
|---|---|
| The program that an agent starts. In the app: `Contents/Resources/mcp/openstyle-mcp`, the place of the Electron app | `crates/openstyle-mcp/` |
| The tools, the check of their input, the settings, and the door between the program and the app | `crates/openstyle-agents/` |
| The tools at work | `crates/openstyle-core/src/agents.rs`, `agents/` |
| Their rows | `crates/openstyle-db/src/agents.rs` |
| The pages show a change at once | `app/Sources/App/AppModel.swift` (`agentChanged`) |

**Gate: no difference that is not on purpose.** `tests/fake-providers/tests/mcp.rs` gives the same calls to the real MCP server of the Electron app and to this one, on the same fictional data. The answers, with the order of their fields, and the rows after all calls are equal. The list of the tools is equal too, so an agent needs no new setup.

- **The door:** a Unix socket `agents/app.sock` in the data folder, with no port and no key. Only the same user of this Mac comes in: the folder has the mode 700 before the socket is there, the file has 600, and each side asks the system who the other one is. The program does not use a folder that others can open. The app opens the door at the start and removes the socket at the end. A socket that stays after a crash goes away at the next start. Anything else at that place, also a link, is an error and stays. The app removes only the socket with the device and the number of its own, through the open folder, so another one in its place stays. A second app with the same data gets no door, and the first one keeps its own.
- **The end:** when the app ends or the person turns the access off, the work on each question ends before that call returns. No step of it runs after that, it changes nothing more, and no page hears of it. The agent hears why. One thing goes to its end: a delete that began to take the sound away, because half a meeting must not stay. The end of the app waits for it. A job that an agent started is a job of the app, and it goes on when the access goes off.
- **Without the app, or with the access off** (`mcp_enabled`), the agent has one tool that says why. It hears when the 50 tools are back.
- **Limits:** a question and an answer have 32 MB at the most, and a longer answer is an error with words. 16 questions run at one time, and the program waits 2 minutes for an answer.
- **A delete** needs `confirm: true`, and its first answer tells the agent to ask the user. While a job runs on a meeting, no agent changes it.
- **What an agent never gets:** the keys, the servers, the voices, and the settings for its own access and for "Always" of Ask.
- **After a change** the open pages read their data again. What the person types stays. Many changes at once are one new look.
- **Real clients:** the official client of MCP 2.4.0 and Claude Code 2.1.358 reach the open app (`real_clients_reach_the_app`, by hand, with settings in an empty folder).
- **Also for the app itself:** each setting of the Electron app that has a check has it here now. `sync.json` has 16 MB at the most, and a link or a pipe with that name is not read. A new transcription takes the old transcript away only when there is a voice model and a sound. The Electron app loses the transcript then.

**Three tools say that this version does not have it:**

| Tool | Why |
|---|---|
| `get_live_transcript` | This app writes no text while it records |
| `get_app_settings`, `set_app_settings` | The place of the pill, the updates, their channel and the start at login do not exist here yet. Phase 3-6 decides about them |

**Seven settings of the Electron app are not in `list_settings`:**

| Setting | Why |
|---|---|
| `live_chat_enabled`, `live_captions_pill` | No text during a recording |
| `meeting_asr_context`, `meeting_folder_show_action_items`, `mlx_llm_keep_ready`, `pill_cancel_button` | Nothing here reads them |
| `llm_task_assignments` | There is no screen for it here. The app only reads what the Electron app wrote, so a change of an agent would work in part |

**Different from the Electron app, on purpose:**

- A wrong input gets a sentence that says what is wrong, where the Electron app only says "HTTP 400".
- A job has `waits` in place of `queued`: it stands in line, without the number of the others.
- `list_models` leaves out the state of the processes and how well a model fits. `recommended` is the one of the page Models: always Gemma 4 E2B. The Electron app chooses it by the memory of the Mac.
- `set_enhanced_segments` gives no path when no file was written.
- `meeting_chat_enabled` is the small window here.

**Not proven:** a whole conversation of an agent with its own model through these tools, and the program in a shipped app. This build has no usual data folder, so the program needs `--user-data`.

## 30. Phase 3-5b Evidence: Import, the AI Apps, Help (2027-01-02)

With `OpenstyleDesignSystem` 1.5.9.

| What | File |
|---|---|
| A file to text | `crates/openstyle-core/src/dictation.rs` (`dictate_file`), `app/Sources/Screens/ImportModel.swift`, `ImportView.swift` |
| Openstyle in Claude Code, pi and Codex | `crates/openstyle-core/src/agents/apps.rs`, `app/Sources/Screens/AgentsModel.swift` |
| The help | `app/Sources/Screens/HelpView.swift` |
| The sidebar, the menus, the first run | `app/Sources/Shell/MainView.swift`, `App/Menus.swift`, `Screens/SetupView.swift` |

- **Import (⌘6):** a sound or video file becomes text as a dictation does: the same voice model, vocabulary, cleanup and history. Before it starts, the page says which model hears the sound and where the sound and the text go. The file stays as it is. The copy for the work is in a folder of its own for this user, and it goes away at the end, also after a fault or a cancel. The work goes on when another page shows, and the result stays there. A meeting with speakers still comes in on the page Meetings.
- **Agents (MCP), in the settings:** one switch for the access, and a row for each app. Openstyle adds itself with the command of the app (`claude mcp add-json`, `pi mcp add`, `codex mcp add`) and never writes a file of it. It reads the files of pi and Claude Code, to see and to keep what is there. Nothing looks for the apps before this section or the step "Voice model" of the first run shows. Only what the app says after a command counts as "Added". Another program with our name stays until the person presses "Use this one". Claude Code cannot replace an entry, so Openstyle first tries the add under another name, keeps the old entry with all its fields, and puts it back when the add fails. After a fault the page shows the command for Terminal.
- **The words about a delete are true:** Openstyle tells the agents to ask first, but it cannot check that they did. The Electron app still promises it (`en.json`, `settings.agents.accessDesc`).
- **The first run** offers it in the last step, in one row, only when one of these apps is on the Mac.
- **Help** has the shortcuts as the person set them, the pages, the links to GitHub without data of the person, and the version. It is also in the menu Help.
- **Compared with the Electron code:** the calls of the three commands, what they leave, the states and the commands for Terminal: equal in 18 cases, with false commands (`tests/fake-providers/tests/agents.rs`, `tools/electron-db/agents.mjs`).
- **Different from the Electron app, on purpose:** an entry of another program is not "Not added" but has its own words, and "Remove" leaves it alone. A build for the work on the app adds itself as `openstyle-native-dev`, so it never takes the place of the real one.

**Not proven:** the real commands of Claude Code, pi and Codex through these buttons. The tests never touch the settings of a person.

## 31. Phase 3-6ab Evidence: The Local Models and the Data of the Electron App (2027-01-02)

| What | File |
|---|---|
| The program for the MLX models | `crates/openstyle-providers/src/worker.rs`, `models.rs`, `scripts/worker` |
| The programs in the app, and the folders of the models | `scripts/programs`, `app/project.yml`, `app/Sources/System/Programs.swift` |
| The first start with the data of the Electron app | `crates/openstyle-db/src/takeover.rs` |

**The local models**

- `whisper-server` and `coreml-asr` are in `Contents/Helpers`, with the signature of the app. `scripts/signature` also refuses a program that needs a newer macOS than the app.
- The MLX program has 157 MB as an archive. The app has a signed file that names it, with its version, its size, its SHA-256 and that of the program in it. The archive is in the app, or the app downloads it. Only the content that the app knows is unpacked, in a folder of its own, and then it takes its place in one step.
- It is in the folder of the Electron app (`~/.cache/freestyle/mlx-asr/runtime/darwin-arm64`) with the same `metadata.json`. The Electron app takes the one of this app when the version is the right one. This app takes only the program that its signed file names: another build of the same version comes again as a download.
- An MLX model is "ready" only with the right program. Its download brings both. After an update of the app, the program renews itself when the person uses such a model and its files are there. An old program never runs.
- **The archive cannot write or point to another place.** The app looks at each entry first: only files and folders in `mlx_asr_worker/`, and links only between the libraries in `_internal/`. No hard link, no device, no path twice, and no path through a link. The links are written last, and then each one must end at a real file there. The real archive has 23 of them.
- **The app looks at the program before each start:** a file and not a link, in real folders, with one name on the disk, executable, and with the right SHA-256. The content counts again after each change of the file. When something is wrong, the model is "not downloaded", and a new download repairs it.
- Limit: a change of a library in `_internal/` shows only when it is a link to the outside. The SHA-256 covers the program itself.
- The app that people have uses the models that are on the Mac already. Each other build keeps its own in its data folder.
- The recommended language model depends on the memory of the Mac, as in the Electron app: SenseNova-Loop 9B from 16 GB on, else Gemma 4 E2B.

**The data**

- Only the app with the id `com.openstyle.app` in its usual folder (`~/Library/Application Support/Openstyle`) takes the data. Each other build refuses a folder with `freestyle.db`.
- The app copies `freestyle.db` and its WAL as files, and looks that they did not change in the meantime. SQLite opens only the copy. It checks the schema, all pages and all keys, writes `openstyle-native.sqlite` under another name, checks that too, and gives it its name in one step. After a fault or a crash there is no half file, and the next start tries again.
- **No byte of the files of the Electron app changes.** So the way back is to install the Electron app again.
- From `settings.json` come the automatic updates, the channel and the place of the pill. The token of a server does not.
- The API keys stay in the rows where they are. Nothing moves to the Keychain.
- The sound of the meetings stays in its folder, and both apps use the same one.

**Limits**

1. What the person makes in this app is not in the Electron app after the way back.
2. A sound that this app deletes, also after its time, is gone for both.
3. Only data of schema 68 (Openstyle 3.3.0) comes over. With older data the app says: install 3.3.0, open it once, then install this one again. It changes nothing.
4. When the person works in the Electron app after the way back and then comes to this app again, the data of the Electron app counts. What this app had stays in `openstyle-native-<seconds>.sqlite`. No screen shows it.

**Proven** with the server code of the Electron app on fictional data: all rows of all tables, also those that are only in the WAL; each byte of the old files; the reads of the Electron app after the way back; older, newer and damaged data; a crash in the middle.

**Proven with real models,** by hand with the GPU lock (`the_programs_of_the_app_hear_a_sentence`): the programs in the built app hear a sentence of the voice of macOS word for word, also from an M4A file. Whisper base, Cohere Transcribe 2 Nano on Core ML, and Qwen3 0.6B with the MLX program of this source. The sound of a person was not used.

**Not proven:** the data of a real person, and the program for the MLX models from a published release.
