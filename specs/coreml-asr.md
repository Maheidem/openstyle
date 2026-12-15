# Spec: Core ML Local ASR (`local-coreml`)

**Status:** Draft (Phase 0 spike & real-Mac benchmark in progress)  
**Target platform:** macOS Apple Silicon (`darwin-arm64`; macOS 14+ for `FluidAudio`, macOS 15+ for `WhisperNotes` multi-function `Frontier` graphs)  
**Provider ID:** `local-coreml` (`COREML_ASR_PROVIDER_ID`)  
**Engine key:** `"coreml"` (`LocalModelEngine` / `LocalEngine`)

---

## 1. Motivation & Goals

Openstyle's local speech-to-text currently runs through two engines:
- **`local-whisper`** (`whisper.cpp`, cross-platform CPU/Metal)
- **`local-mlx`** (`mlx-audio` Python worker, Apple Silicon GPU/unified memory)

MLX models deliver strong quality, but come with two structural costs on Apple Silicon Macs:
1. **High GPU/unified-memory footprint** — e.g. `cohere-transcribe-2.0-nano-8bit` in MLX needs `~3 GB` RAM and `cohere-transcribe-2.0-8bit` needs `~5 GB` RAM (`apps/server/src/lib/mlx-asr/constants.ts`). On 8–16 GB Macs, or alongside a local LLM (`Gemma 4 E2B` / `E4B`) and meeting search embeddings, GPU memory pressure triggers swap or forces unloading.
2. **Managed Python worker (~320 MB)** — separate runtime download, cold-start latency, and Metal contention with MLX LLM inference.

Running ASR on **Apple Core ML / Apple Neural Engine (ANE)** eliminates both bottlenecks:
- **~60–215 MiB peak memory** (15–30× smaller than MLX) — can stay warm in memory continuously without competing with MLX GPU memory for Enhance/Summarize/Ask LLMs.
- **70×–166× real-time throughput** with **native 10 ms word timestamps** (automatically skipping the 1.2 GB `Qwen3-ForcedAligner` download and pass in Meeting Mode).
- **Native Swift binary** (~few MB), reusing Openstyle's existing `compile-native.js` / SwiftPM pipeline (`apps/electron/native/fluidaudio-diarize/`).

### Non-Goals
- Replacing `local-mlx` or `local-whisper` — Core ML lives alongside them under the **Built-in** voice group with a clear **Core ML** badge.
- Supporting Intel Macs, Windows, or Linux (`local-coreml` is gated to `darwin && arm64`, with per-model `minMacOsMajor`).
- Supporting arbitrary unverified user-supplied Core ML repos in v1 (curated catalog first; custom Core ML repos require graph/tokenizer adapters).

---

## 2. Architecture: One Persistent Swift Worker, Pluggable Backends

Instead of spawning a one-shot CLI per utterance (where Core ML load + ANE specialization dominates latency) or building separate binaries per model publisher, Openstyle ships **one persistent Swift worker**:

```
apps/electron/native/coreml-asr/   (SwiftPM package → resources/bin/darwin-arm64/coreml-asr)
├── Package.swift                  (depends on FluidAudio >= 0.18.7)
└── Sources/coreml-asr/
    ├── main.swift                 (fd-1 redirect, --guard parent-death watchdog, JSONL loop)
    ├── Protocol.swift             (JSONL request/response structs)
    ├── Backend.swift              (CoreMlAsrBackend protocol)
    ├── FluidAudioBackend.swift    (Cohere 2.0 Nano, Cohere 2.0 Full, Parakeet v3 + vocab, Qwen3-ASR)
    ├── WhisperNotesBackend.swift  (whispernotes/cohere-transcribe-2-nano-coreml runtime adapter)
    └── WhisperNotes/              (vendored Apache-2.0 Runtime.swift + Sources/*.swift)
```

### Why two backends inside one worker?
1. **`whispernotes` backend (`whispernotes/cohere-transcribe-2-nano-coreml`)**
   - Fastest & lightest published Core ML conversion of Cohere Transcribe 2 Nano (82× RT single, 166× RT batch, 106 MiB warm peak, native word timestamps, Apache 2.0).
   - Ships `.mlpackage` files in a pinned 519 MB ZIP — requires **on-device compilation via `MLModel.compileModel(at:)`** (no Xcode!) on first download, cached into `<modelCacheDir>/coreml-asr/<modelId>/compiled/`.
   - Requires macOS 15+ for `Frontier.mlpackage` (`single`/`batch` modes); `original` mode uses the 4 base packages.
2. **`fluidaudio` backend (`FluidInference/FluidAudio` `>= 0.18.7`)**
   - Already a SwiftPM dependency of Openstyle (`apps/electron/native/fluidaudio-diarize/Package.swift`).
   - Ships **pre-compiled `.mlmodelc`** directly on Hugging Face (zero compilation delay on user Macs).
   - Unlocks a full Core ML fleet under one SDK:
     - `FluidInference/cohere-transcribe-2.0-nano-coreml` (10 ms word timestamps, ~63 MB flat RSS, fp16 ANE `pow` fix in v0.18.7)
     - `FluidInference/cohere-transcribe-2.0-coreml` (Full 2B Cohere Transcribe 2.0 on ANE + 10 ms word timestamps)
     - `FluidInference/parakeet-tdt-0.6b-v3-coreml` (25 EU languages + **decode-time custom vocabulary** `setCustomVocabulary` in v0.18.7)
     - `FluidInference/qwen3-asr-0.6b-coreml` (Qwen3-ASR 0.6B on ANE)

*(Final default catalog selection between WhisperNotes Nano vs FluidAudio Nano, and whether both ship or one wins, will be decided from the Phase 0 benchmark table in §8 below.)*

---

## 3. Worker Wire Protocol & Process Hygiene

Mirrors `apps/server/src/lib/mlx-asr/server.ts` while enforcing speech-engineering laws `L039` and `L044`:

1. **FD hygiene (`L039`)**: At startup, before importing/touching Core ML or FluidAudio, `dup(STDOUT_FILENO)` into a private `protocolFd`, then `dup2(STDERR_FILENO, STDOUT_FILENO)`. All Apple/CoreML/FluidAudio stray logs land on `stderr`; **only** JSONL protocol responses ever touch `protocolFd`.
2. **Parent-death guard (`L044`)**: Node passes `--guard-stdin` (and closes stdin on exit); a background reader thread in Swift detects EOF on `stdin` immediately and calls `_exit(0)`, guaranteeing zero orphan workers if Node is `kill -9`'d.
3. **JSONL Messages (Node → Swift):**
   - `{"id":1,"type":"compile","backend":"whispernotes","weightsZip":"...","runtimeDir":"...","profile":"M5","outDir":"..."}` → runs `MLModel.compileModel(at:)` offline (no Xcode), writes `.mlmodelc` bundles + checksum marker, emits progress events on `stderr` and `{"id":1,"type":"compiled"}` on `protocolFd`.
   - `{"id":2,"type":"load","backend":"whispernotes"|"fluidaudio","modelId":"...","modelDir":"...","mode":"single"|"batch","language":"en"}` → loads/warms Core ML handles, replies `{"id":2,"type":"ready","model":"...","loadMs":...}`.
   - `{"id":3,"type":"transcribe","audioPath":"...","pcmSampleRate":16000,"language":"pt","wordTimestamps":true,"vocab":["..."]}` → replies `{"id":3,"type":"result","text":"...","language":"...","words":[{"text":"...","start":0.12,"end":0.34}],"elapsedMs":...}`.
   - `{"id":4,"type":"transcribe_batch","audioPaths":["..."],"language":"pt","wordTimestamps":true}` → optional parallel multi-window batch mode for long meeting transcriptions (up to 6 lanes on M-series in WhisperNotes `batch`).
   - `{"id":5,"type":"unload"}` / `{"id":6,"type":"shutdown"}` → drops model handles cleanly and exits.
4. **Retention / Keep-alive**: Reuses the same idle-unload pattern as `mlx-asr/server.ts` (configurable keep-alive, default warm across dictations because ANE RSS is only ~60–110 MiB).

---

## 4. Model Catalog & Storage Layout

Models download on demand into `modelCacheDir("coreml-asr", modelId)` (`~/.cache/freestyle/coreml-asr/<modelId>/`, respecting `OPENSTYLE_MODEL_CACHE_DIR` for isolated/Dev installs — `apps/server/src/lib/model-cache.ts:28`).

### Candidate Initial Catalog

| Catalog ID | Display Name | Backend | Family | Disk | Peak RAM | Native Word Timestamps | Custom Vocab | Min macOS |
|---|---|---|---|---:|---:|:---:|:---:|:---:|
| `cohere-2-nano-wn` | Cohere Transcribe 2 Nano (Core ML) | `whispernotes` | `cohere-asr-v2` | ~520 MB (+ compiled `.mlmodelc`) | ~106–213 MiB | Yes (10 ms) | No | 15.0 |
| `cohere-2-nano-fa` | Cohere Transcribe 2 Nano (FluidAudio) | `fluidaudio` | `cohere-asr-v2` | ~520 MB | ~63 MiB | Yes (10 ms) | No | 14.0 |
| `cohere-2-full-fa` | Cohere Transcribe 2 (Core ML) | `fluidaudio` | `cohere-asr-v2` | ~2.1 GB | TBD (Phase 0) | Yes (10 ms) | No | 14.0 |
| `parakeet-tdt-0.6b-v3-fa` | Parakeet v3 (Core ML) | `fluidaudio` | `parakeet` | ~650 MB | TBD (Phase 0) | Yes | Yes (decode-time) | 14.0 |
| `qwen3-0.6b-fa` | Qwen3 Fast (Core ML) | `fluidaudio` | `qwen3-asr` | TBD (Phase 0) | TBD (Phase 0) | No | No | 14.0 |

*(Note: After Phase 0 benchmarks, we will pick the single best Cohere 2 Nano entry so users are not confused by two duplicate "Cohere 2 Nano (Core ML)" rows, unless there is a compelling reason to expose both.)*

### Language & Bias Rules
- **Cohere (`cohere-asr-v2`)**: Fixed 14-language set (`ar, de, el, en, es, fr, it, ja, ko, nl, pl, pt, vi, zh`). Does **not** auto-detect language — when `opts.language` is omitted/`"auto"`, resolve to the user's primary configured language (`getLanguagesSetting()[0] ?? "en"`). `detectedLanguage()` returns `undefined` (same as `apps/server/src/lib/streaming/providers/mlx-local.ts:42`).
- **Parakeet (`parakeet`)**: Fixed 25-European-language set; supports decode-time `vocab` term list via `FluidAudio v0.18.7`'s `setCustomVocabulary()` (new bias kind `{ kind: "coreml-vocab", terms: string[] }` or mapped from existing `vocabularyBiasTerms()`).
- **Vocabulary prompt**: `providerTakesPrompt("local-coreml")` stays `false` (no free-text prompt injection, so zero prompt-leak risk).

---

## 5. Openstyle Integration Touchpoints

### Server (`apps/server`)
1. **New module `apps/server/src/lib/coreml-asr/`**:
   - `constants.ts` — `COREML_ASR_PROVIDER_ID = "local-coreml"`, `COREML_ASR_PROVIDER_NAME = "Local Core ML"`, platform check (`isAppleSiliconMac()` + macOS major version), catalog definitions.
   - `binary.ts` — candidate-list lookup for `coreml-asr` binary (mirroring `apps/server/src/lib/meetings/diarize.ts:90-110`: `process.resourcesPath/bin/coreml-asr`, then `cwd/resources/bin/darwin-arm64/coreml-asr`).
   - `models.ts` — HF download (atomic temp dir + SHA-256 verification), compile step for `.mlpackage` models (`status: "compiling"` or `"verifying"`), status map, cancel, delete + `coremlDeleteBlocker()` via `apps/server/src/lib/local-model-delete.ts`.
   - `server.ts` — persistent child process manager, JSONL request queue, keep-alive unload timer, `ensureCoreMlServerRunning`, `startCoreMlInBackground`, `transcribeWithCoreMlAsr`, `stopCoreMlServer`.
2. **Provider & Registry**:
   - `apps/server/src/lib/streaming/providers/coreml-local.ts` — `CoreMlLocalTranscriptionProvider` + `CoreMlLocalSessionTransport` (`supportsStreaming = false`, `supportsSessionTransport = true`, pre-loads worker during dictation capture).
   - `apps/server/src/lib/streaming/registry.ts:15-24` — register `CoreMlLocalTranscriptionProvider`.
   - `apps/server/src/lib/streaming/local-providers.ts:7-11` — add `COREML_ASR_PROVIDER_ID`.
3. **Routes**:
   - `apps/server/src/routes/coreml-asr.ts` — `GET /status`, `POST /models/:model/download`, `POST /models/:model/cancel`, `DELETE /models/:model`, `POST /server/start`, `POST /server/stop`.
   - `apps/server/src/routes/index.ts:68` — mount `.route("/coreml-asr", coremlAsr)`.
   - `apps/server/src/routes/models.ts` — include downloaded/catalog `local-coreml` voice models in `GET /api/models/available`.
   - `apps/server/src/routes/transcribe.ts:127-152` — pre-warm `local-coreml` in `POST /api/transcribe/pre-warm` (`warming: "coreml"`).
4. **Meetings, Word Timestamps, Disk Usage & Missing Models**:
   - `apps/server/src/lib/mlx-asr/aligner.ts:84-92` — `modelHasNativeWordTimestamps()` returns `true` for `local-coreml` models with `nativeWordTimestamps: true` (skips downloading/running `Qwen3-ForcedAligner`).
   - `apps/server/src/lib/meetings/transcriber.ts` — dictation-yield handling + native word timestamps pass-through (and optional `transcribe_batch` fast path for long meetings).
   - `apps/server/src/lib/meetings/live/loop.ts` — support `local-coreml` in the live meeting loop (same pattern as `local-mlx`).
   - `apps/server/src/lib/model-disk-usage.ts:46` — add `"coreml"` to `LocalModelEngine` and `listModelDiskUse()`.
   - `apps/server/src/lib/model-missing.ts:27-48` & `packages/validations/src/model-missing.ts:7` — add `"coreml"` to `LocalModelRef` / `voiceRef()`.

### Electron Packaging (`apps/electron`)
- `apps/electron/native/coreml-asr/` — SwiftPM package.
- `apps/electron/scripts/compile-native.js` — add `compileCoreMlAsr()` alongside `compileFluidAudioDiarizer()` (builds `coreml-asr` in release mode for `arm64`, copies to `resources/bin/darwin-arm64/coreml-asr`, calls `devSign`).
- `apps/electron/scripts/verify-native-binaries.mjs:15-41` — require `coreml-asr` on `darwin-arm64`.
- `apps/electron/electron-builder.yml` — already copies `resources/bin/${os}-${arch}` to `Contents/Resources/bin`, so `coreml-asr` ships automatically.

### Renderer UI (`apps/electron/src/renderer/src/`)
- `lib/models.ts:37-139` — add `"coreml"` to `LocalEngine`, `"local-coreml"` to `VOICE_PROVIDERS` and `PROVIDER_DISPLAY_NAMES` (`"Local Core ML"`).
- `pages/models/source-picker.tsx:25-29` — add `"local-coreml"` to `BUILTIN_PROVIDERS` (appears under **Built-in** alongside MLX and Whisper).
- `pages/models/use-models.ts` & `pages/models/model-list.tsx` — fetch `/api/coreml-asr/status`, merge into `voiceItems` with a **Core ML** badge (`Core ML · ANE`), support download / compiling progress / cancel / delete / select.
- `pages/models/meeting-model-timing.ts:9-30` — recognize `local-coreml` models with native word timestamps so the Meeting Model row shows "Native word timing" instead of requesting the Qwen3 aligner.

---

## 6. Key Risks & Mitigations

| Risk | Mitigation |
|---|---|
| `whispernotes` `.mlpackage` compilation fails without Xcode (`MLModel.compileModel(at:)`) | **Verified in Phase 0 spike** (test compiling via Swift `MLModel.compileModel(at:)` directly without invoking `xcrun coremlcompiler`). If `Frontier.mlpackage` fails runtime compilation, either pre-compile `.mlmodelc` in release assets or use `FluidAudio` `.mlmodelc` exclusively. |
| Core ML / FluidAudio logs corrupt JSONL `stdout` | `dup(1)` protocol FD + `dup2(2, 1)` before Core ML loads (`L039`). Verified by unit test asserting clean JSONL output. |
| Orphan Swift worker after Electron crash | `--guard-stdin` EOF watchdog exits immediately (`L044`). |
| Cohere language mismatch when user leaves language on `"auto"` | Explicitly resolve to primary configured language (`languages[0] ?? "en"`) and surface supported-language badge in UI (matching existing MLX Cohere behavior). |
| `FluidAudio` `0.15.6` → `0.18.7` API changes if shared with `fluidaudio-diarize` | Keep `coreml-asr` as a separate SwiftPM package first (`FluidAudio >= 0.18.7`), leaving `fluidaudio-diarize` untouched until diarization is separately tested/upgraded. |
| Memory footprint measurement misses ANE/Metal allocations | Measure `phys_footprint` (`footprint` / `task_vm_info`) alongside RSS in Phase 0 (`L036`). |

---

## 7. Phased Delivery Plan

- **Phase 0 (Now) — Local Spike & Benchmark on M5 Max:**
  1. Download `whispernotes/cohere-transcribe-2-nano-coreml` into isolated scratch dir; test **runtime `MLModel.compileModel(at:)` (no `xcrun coremlcompiler`)** AND benchmark `single` / `batch` / `original` modes.
  2. Build minimal SwiftPM spike against `FluidAudio v0.18.7`; benchmark `Cohere 2.0 Nano`, `Cohere 2.0 Full`, and `Parakeet TDT v3` (+ `setCustomVocabulary`).
  3. Measure: cold load time, warm RTF, `phys_footprint` & RSS, word-timestamp integrity, and accuracy on EN + PT-BR clips (and private eval meeting audio, numbers only — zero transcript logging).
  4. Record measured results in §8 below and finalize the catalog before writing app code.
- **Phase 1 — Native Swift Worker (`apps/electron/native/coreml-asr/`)**: Production JSONL daemon, FD isolation, parent-death guard, `compile-native.js` & `verify-native-binaries.mjs` wiring, Swift/Node protocol tests.
- **Phase 2 — Server Engine & Provider (`apps/server`)**: `lib/coreml-asr/*`, `providers/coreml-local.ts`, `/api/coreml-asr` routes, `/api/transcribe/pre-warm`, native word timestamps in `aligner.ts`, `meetings/transcriber.ts` & `live/loop.ts`, disk usage & missing-model tracking, unit tests.
- **Phase 3 — Renderer UI & E2E Proof (`apps/electron`)**: Models page Built-in integration with Core ML badge, download/compile progress, meeting word-timing row, isolated app QA (dictation + meeting transcription + light/dark check + worker RSS).

---

## 8. Phase 0 Benchmark Results (Apple M5 Max, 128 GB, macOS 27.2.1, Swift 6.4.4)

**Test inputs (16 kHz mono PCM16 WAV):**
- `en_test.wav` (14.38 s, synthetic EN technical speech)
- `pt_test.wav` (17.39 s, synthetic PT-BR technical speech)
- `gold_300s.wav` (300.0 s read-only slice of private gold meeting `ca70f895/system.wav` — timing, memory, word count, and pairwise normalized edit-distance only; zero transcript logged; scratch copy deleted immediately after measurement).

### Key Finding 1 — WhisperNotes `.mlpackage` Runtime Compilation Works Without Xcode
Compiling all 5 `.mlpackage` bundles (`CohereEncoder`, `NanoCrossKV`, `NanoDecoderStep`, `NanoBoundary`, `Frontier`) via macOS's built-in `MLModel.compileModel(at:)` (zero `xcrun coremlcompiler`, zero Xcode) succeeded cleanly:
- **Runtime compile wall time:** `1.05 s`
- **Compile peak memory:** `106.1 MiB phys_footprint` (`204.5 MiB maxrss`)

### Key Finding 2 — Side-by-Side Core ML Benchmark Table

| Engine / Model | Mode | Disk | Warm-Cache Load | EN 14.4 s (warm) | PT-BR 17.4 s (warm) | Gold 300 s (5 min) | `phys_footprint` (1 session) | Native Word Timestamps | Auto Language Detect |
|---|---|---:|---:|---:|---:|---:|---:|:---:|:---:|
| **WhisperNotes** Cohere 2 Nano | `original` | ~520 MB (+ compiled) | 1.80 s | **116 ms** (124× RT) | **172 ms** (101× RT) | **1.92 s** (156× RT) | **78.4 MiB** | Yes (10 ms) | No (explicit lang) |
| **WhisperNotes** Cohere 2 Nano | `single` | ~520 MB (+ compiled) | 20.1 s first-ever ANE compile; ~0.26 s warm | **103 ms** (140× RT) | **162 ms** (107× RT) | **2.03 s** (148× RT) | **134.3 MiB** | Yes (10 ms) | No (explicit lang) |
| **WhisperNotes** Cohere 2 Nano | `batch` (6 lanes) | ~520 MB (+ compiled) | 2.44 s | 171 ms (84× RT) | 236 ms (74× RT) | **0.96 s** (**312× RT**) | **249.2 MiB** | Yes (10 ms) | No (explicit lang) |
| **FluidAudio v0.18.7** Cohere 2 Nano (`q8`) | `c1` / `c4` | **585 MB** (`.mlmodelc`) | 13.0 s first-ever; **0.174 s** warm | 200 ms (72× RT) | 235 ms (74× RT) | 2.79 s (`c1`) / **2.46 s** (`c4`, 122× RT) | 505–683 MiB | Yes (10 ms) | **Yes (`<|unklang|>`)** |
| **FluidAudio v0.18.7** Parakeet TDT 0.6B v3 | TDT | ~650 MB (`.mlmodelc`) | 11.2 s first-ever; **0.083 s** warm | **60 ms** (**240× RT**) | **106 ms** (164× RT) | 2.69 s (111× RT) | **89–102 MiB** | Yes (token timings) | Yes (25 EU langs) |

### Key Finding 3 — Accuracy & Agreement
- **EN & PT-BR synthetic clips:** WhisperNotes (`original`, `single`, `batch`) and FluidAudio (`cohere-2.0-nano` `q8`, both explicit language AND `language: nil` auto-detect) produced **100% identical transcripts** (character-for-character!). Cohere 2 Nano produced cleaner PT-BR grammar/punctuation than Parakeet v3 (which introduced two minor Portuguese artifacts).
- **Gold 300 s (`ca70f895`) pairwise word agreement (numbers only):**
  - `wn_single` vs `wn_batch` vs `wn_orig`: **0.00% diff** (519 words, exact match across all 3 modes).
  - `wn_single` vs `fa_cohere`: **2.50% diff** (519 vs 517 words — explained by chunking boundaries: 11 quiet-cut windows vs FluidAudio's 35 s / 5 s sliding-window stitch).
  - `fa_cohere` vs `fa_parakeet`: **7.54% diff** (517 vs 512 words).
- **FluidAudio `Cohere 2.0 Full` (`FluidInference/cohere-transcribe-2.0-coreml`)**: Ships FP16-only (`3.95 GB` encoder + `302 MB` decoder + `85 MB` alignment head = **~4.34 GB** on disk) because INT8 quantization degrades 2.0 Full's accuracy (`CohereAsrConfig.swift:153-155`).

### Architectural Takeaways for Phase 1–3
1. **Both backends earn their place in `coreml-asr`:**
   - **WhisperNotes backend (`cohere-2-nano-wn`)**: Unbeatable for **memory (78–134 MiB `phys_footprint` vs 505–683 MiB in FluidAudio!)** and **raw throughput (`103 ms` dictation, `0.96 s` / `312× RT` for 5 min meeting batch)** on macOS 15+ when language is known (explicit language setting or locked meeting language). Default `original` or `single` for dictation (`78–134 MiB`), `batch` for meeting transcription (`312× RT`).
   - **FluidAudio v0.18.7 backend**: Essential for **auto-language detection (`language: nil`) on Cohere 2 Nano**, **Cohere 2.0 Full (FP16)**, **Parakeet TDT v3** (`89 MiB`, `240× RT`, decode-time custom vocabulary), and **macOS 14 compatibility**.
2. **Cold-start UX:** On the very first run of a freshly downloaded Core ML model, macOS ANE performs a one-time graph specialization (`11–20 s`); subsequent process restarts load in **`0.08–0.17 s` (FluidAudio)** or **`1.8 s` (WhisperNotes `original`)**. We should trigger a one-time silent warm-up right after download/compile finishes (during the `"verifying"` / `"compiling"` phase) so the user's first dictation is already instant (`< 200 ms`).

