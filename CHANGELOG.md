# Changelog

## 3.3.0

### New Features ✨

#### People & Speaker Identification
- **3-layer automatic speaker identification**: combines local voiceprints, calendar 1-on-1 matching, and LLM speaker identification to name meeting participants automatically. by @Maheidem in [#477](https://github.com/Maheidem/openstyle/pull/477)
- **People page & Living Person Dossier**: manage local voiceprints with a detail pane, aliases, meeting metrics, RMS-aware audio clips, recurring unknowns, library scan, owner identity, editable dossiers, and automatic onboarding opt-in. by @Maheidem in [#482](https://github.com/Maheidem/openstyle/pull/482), [#483](https://github.com/Maheidem/openstyle/pull/483), [#484](https://github.com/Maheidem/openstyle/pull/484) and [#486](https://github.com/Maheidem/openstyle/pull/486)
- **Voiceprint hygiene & feedback**: dismiss "No speech / Noise" clips, record negative feedback, auto-rebuild voiceprints on edit or merge, and autocomplete known speakers when renaming. by @Maheidem in [#488](https://github.com/Maheidem/openstyle/pull/488) and [#489](https://github.com/Maheidem/openstyle/pull/489)

#### Speech Recognition & Local Models
- **Local Core ML speech recognition**: run WhisperNotes and FluidAudio ASR models natively via Apple Neural Engine / Core ML. by @Maheidem in [#493](https://github.com/Maheidem/openstyle/pull/493)
- **Cohere Transcribe 2 clean vs. verbatim mode**: switch between built-in clean formatting and verbatim output directly in model settings. by @Maheidem in [#494](https://github.com/Maheidem/openstyle/pull/494)
- **Cleanup mode controls in Models**: configure dictation cleanup mode directly from the Models pair card. by @Maheidem in [#496](https://github.com/Maheidem/openstyle/pull/496)
- **Faster local MLX inference**: auto-downloaded DFlash2 speculative decoding with JSON grammar support, SenseNova-Loop 9B prefix-cache optimizations, and sub-10 GB optimizations (PLD, Gemma 4 E4B Assistant, shared-prefix Summarize). by @Maheidem in [#478](https://github.com/Maheidem/openstyle/pull/478), [#479](https://github.com/Maheidem/openstyle/pull/479) and [#480](https://github.com/Maheidem/openstyle/pull/480)
- **RAM-tier onboarding recommendations**: tailor default model suggestions (Cohere + SenseNova-Loop 9B) to the Mac's available memory. by @Maheidem in [#481](https://github.com/Maheidem/openstyle/pull/481)

#### Meetings, Settings & Localization
- **Click-to-play transcript segments**: click any segment in a meeting transcript to hear its audio clip. by @Maheidem in [#490](https://github.com/Maheidem/openstyle/pull/490)
- **Meeting audio retention control**: choose how long meeting audio is kept in Settings, including a "Never delete" option. by @Maheidem in [#492](https://github.com/Maheidem/openstyle/pull/492)
- **Expanded localization**: complete i18n coverage for People, onboarding, and the LLM inspector with 100% Pt-BR parity. by @Maheidem in [#487](https://github.com/Maheidem/openstyle/pull/487)

### Bug Fixes 🐛
- Pin `mlx-metal` wheel to `macosx_14_0_arm64` so the MLX worker runs reliably on macOS 14–27. by @Maheidem in [#485](https://github.com/Maheidem/openstyle/pull/485)
- Resolve known person aliases in speaker rename autocomplete. by @Maheidem in [#491](https://github.com/Maheidem/openstyle/pull/491)
- Harden calendar 1-on-1 speaker ID, dossier token cap, and voiceprint hygiene. by @Maheidem in [#495](https://github.com/Maheidem/openstyle/pull/495)

## 3.3.0-alpha.10

### Bug Fixes 🐛

- (meetings) Harden calendar 1-on-1 speaker ID, dossier token cap, and voiceprint hygiene by @Maheidem in [#495](https://github.com/Maheidem/openstyle/pull/495)

## 3.3.0-alpha.9

### New Features ✨

- (asr) Expose Cohere Transcribe 2 built-in clean vs verbatim mode by @Maheidem in [#494](https://github.com/Maheidem/openstyle/pull/494)

## 3.3.0-alpha.8

### New Features ✨

- (asr) Local Core ML speech recognition (WhisperNotes + FluidAudio) by @Maheidem in [#493](https://github.com/Maheidem/openstyle/pull/493)
- (settings) Expose meeting audio retention control with Never delete option by @Maheidem in [#492](https://github.com/Maheidem/openstyle/pull/492)

### Bug Fixes 🐛

- (meetings) Resolve known person aliases in speaker rename autocomplete by @Maheidem in [#491](https://github.com/Maheidem/openstyle/pull/491)

## 3.3.0-alpha.7

### New Features ✨

- (meetings) Click-to-play audio clip on transcript segments by @Maheidem in [#490](https://github.com/Maheidem/openstyle/pull/490)
- (people) No speech/Noise dismissal, auto-rebuild & RMS-aware audio preview by @Maheidem in [#489](https://github.com/Maheidem/openstyle/pull/489)

## 3.3.0-alpha.6

### New Features ✨

- (people) Voiceprint hygiene, negative feedback, rebuild on edit/merge & speaker autocomplete by @Maheidem in [#488](https://github.com/Maheidem/openstyle/pull/488)

## 3.3.0-alpha.5

### New Features ✨

- (i18n) People, onboarding & inspector i18n + 100% Pt-BR parity by @Maheidem in [#487](https://github.com/Maheidem/openstyle/pull/487)
- (people) People v3.1 UI, owner identity, dossier edit, inspector & folder fixes by @Maheidem in [#486](https://github.com/Maheidem/openstyle/pull/486)

## 3.3.0-alpha.4

### New Features ✨

- People v3 — Living Person Dossier + automatic onboarding opt-in by @Maheidem in [#484](https://github.com/Maheidem/openstyle/pull/484)
- People v2 (detail pane, audio clips, metrics, aliases, library scan, recurring unknowns) by @Maheidem in [#483](https://github.com/Maheidem/openstyle/pull/483)

### Bug Fixes 🐛

- (mlx) Pin mlx-metal wheel to macosx_14_0_arm64 so worker runs on macOS 14–27 by @Maheidem in [#485](https://github.com/Maheidem/openstyle/pull/485)

## 3.3.0-alpha.3

### New Features ✨

- (onboarding) RAM-tier model recommendations (Cohere + SenseNova-Loop 9B) and v3.3 copy by @Maheidem in [#481](https://github.com/Maheidem/openstyle/pull/481)
- Add People page to manage local voiceprints by @Maheidem in [#482](https://github.com/Maheidem/openstyle/pull/482)

## 3.3.0-alpha.2

### New Features ✨

- (mlx) Auto-download DFlash2 draft + JSON grammar speculative decoding by @Maheidem in [#479](https://github.com/Maheidem/openstyle/pull/479)

### Internal Changes 🔧

#### Mlx

- Sub-10GB super-optimizations (PLD, Gemma 4 E4B Assistant, Shared-Prefix Summarize) by @Maheidem in [#480](https://github.com/Maheidem/openstyle/pull/480)
- Optimize SenseNova-Loop 9B (2x2 Sinkhorn, drop vision, prefix cache, DFlash2) by @Maheidem in [#478](https://github.com/Maheidem/openstyle/pull/478)

## 3.3.0-alpha.1

### New Features ✨

- (meetings) 3-layer automatic speaker identification (voiceprints, calendar 1-on-1, upgraded LLM) by @Maheidem in [#477](https://github.com/Maheidem/openstyle/pull/477)

### Documentation 📚

- (site) Refresh landing page design, copy, and 3.2.0 captures by @Maheidem in [#476](https://github.com/Maheidem/openstyle/pull/476)

## 3.2.0

- No documented changes.

## 3.2.0-alpha.9

### Bug Fixes 🐛

#### Ask

- Hybrid centered chat layout, asymmetric bubbles, and sidebar divider by @Maheidem in [#475](https://github.com/Maheidem/openstyle/pull/475)
- Restore scrolling in Meeting & Folder Ask tabs by @Maheidem in [#474](https://github.com/Maheidem/openstyle/pull/474)

## 3.2.0-alpha.8

### New Features ✨

- (ask) Revamp Ask UI with AI Elements, source snippet popovers, and thread management by @Maheidem in [#473](https://github.com/Maheidem/openstyle/pull/473)

## 3.2.0-alpha.7

### New Features ✨

- (llm) Add Qwen 4, Inkling 2, SenseNova-Loop 9B & LFM3 profiles and mlx-vlm catalog support by @Maheidem in [#472](https://github.com/Maheidem/openstyle/pull/472)

## 3.2.0-alpha.6

### Bug Fixes 🐛

- (mlx-asr) Remove Forced Aligner dependency when using Cohere by @Maheidem in [#471](https://github.com/Maheidem/openstyle/pull/471)

## 3.2.0-alpha.5

### New Features ✨

- (mlx-asr) Add native Cohere Transcribe 2.0 support by @Maheidem in [#470](https://github.com/Maheidem/openstyle/pull/470)

## 3.2.0-alpha.4

### New Features ✨

- (meetings) Add folder curation, item dismissal, tightened summary prompts, and compact overview UI by @Maheidem in [#469](https://github.com/Maheidem/openstyle/pull/469)

## 3.2.0-alpha.3

### Bug Fixes 🐛

- (meetings) Toggle folder open action items in settings and add neutral default folder color swatch by @Maheidem in [#468](https://github.com/Maheidem/openstyle/pull/468)

## 3.2.0-alpha.2

### Bug Fixes 🐛

- Ask now renders Markdown tables cleanly, includes your owner name and calendar attendees when identifying speakers, avoids duplicate summary source chips in long meetings, and proposes speaker update confirmation cards automatically. by @Maheidem in [#467](https://github.com/Maheidem/openstyle/pull/467)

## 3.2.0-alpha.1

### New Features ✨

#### Ask

- Rebuilt Ask chat with conversational Markdown responses, live SSE streaming, clickable inline `[S#]` citations, real multi-turn conversation history, a Stop button that preserves partial replies, and MLX KV prefix caching for faster responses on Gemma 4 E2B/E4B. by @Maheidem in [#466](https://github.com/Maheidem/openstyle/pull/466)
- Added 5 reversible write actions in Ask (mark/reopen action items, add/remove meeting tags, move meetings / create folders, rename meetings, rename/merge speakers) with 1-click Apply, Dismiss, and "Always allow for this project" controls (manageable in Settings > Ask). by @Maheidem in [#466](https://github.com/Maheidem/openstyle/pull/466)

## 3.1.0

### New Features ✨

#### Meetings
- Connect an AI agent: a new Settings > Agents screen and a one-click "Connect your agent" card for Claude Code, pi and Codex. Through MCP, agents can read and change meetings, folders, vocabulary and settings, rewrite summaries, fix enhanced transcripts and set attendees. by @Maheidem in [#426](https://github.com/Maheidem/openstyle/pull/426), [#427](https://github.com/Maheidem/openstyle/pull/427) and [#428](https://github.com/Maheidem/openstyle/pull/428)
- Sub-folders: organize meetings two levels deep. by @Maheidem in [#441](https://github.com/Maheidem/openstyle/pull/441)
- AI title for new and imported meetings. by @Maheidem in [#442](https://github.com/Maheidem/openstyle/pull/442)
- Import WebM, MKV and FLAC recordings, and link a meeting to a calendar event. by @Maheidem in [#446](https://github.com/Maheidem/openstyle/pull/446)
- Click a transcript speaker chip to edit the name inline. by @Maheidem in [#449](https://github.com/Maheidem/openstyle/pull/449)
- Live view works with any transcription model. by @Maheidem in [#464](https://github.com/Maheidem/openstyle/pull/464)

#### Other
- Per-language WPM and words share in History. by @Maheidem in [#444](https://github.com/Maheidem/openstyle/pull/444)
- Refresh button on configured model servers. by @Maheidem in [#458](https://github.com/Maheidem/openstyle/pull/458)

### Bug Fixes 🐛
- Agent tools now page long lists, and the live transcript cursor no longer skips lines. by @Maheidem in [#435](https://github.com/Maheidem/openstyle/pull/435)
- Summary instructions popover stays inside the window. by @Maheidem in [#437](https://github.com/Maheidem/openstyle/pull/437)
- One speaker chip opens exactly one name popover. by @Maheidem in [#457](https://github.com/Maheidem/openstyle/pull/457)
- Speaker name box opens empty with invite and given names. by @Maheidem in [#459](https://github.com/Maheidem/openstyle/pull/459)

## 3.1.0-alpha.9

### New Features ✨

- (meetings) Live view works with any transcription model by @Maheidem in [#464](https://github.com/Maheidem/openstyle/pull/464)

### Other

- docs/working-rules by @Maheidem in [#462](https://github.com/Maheidem/openstyle/pull/462)

## 3.1.0-alpha.8

### New Features ✨

- (models) Refresh button on configured servers by @Maheidem in [#458](https://github.com/Maheidem/openstyle/pull/458)

### Bug Fixes 🐛

- (meetings) Speaker name box opens empty with invite and given names by @Maheidem in [#459](https://github.com/Maheidem/openstyle/pull/459)

## 3.1.0-alpha.7

### New Features ✨

- (proto) Pnpm proto — spec-driven high-fidelity prototypes by @Maheidem in [#456](https://github.com/Maheidem/openstyle/pull/456)

### Bug Fixes 🐛

- (meetings) One speaker chip opens one name popover by @Maheidem in [#457](https://github.com/Maheidem/openstyle/pull/457)

### Documentation 📚

- (skills) Tune the pi release runbook by @Maheidem in [#454](https://github.com/Maheidem/openstyle/pull/454)

### Internal Changes 🔧

- (pi) Pi-only skills and one helper script per ship step by @Maheidem in [#455](https://github.com/Maheidem/openstyle/pull/455)

## 3.1.0-alpha.6

### New Features ✨

#### Meetings

- Click the transcript speaker chip to edit the name inline by @Maheidem in [#449](https://github.com/Maheidem/openstyle/pull/449)
- Import WebM/MKV/FLAC and link a calendar event by @Maheidem in [#446](https://github.com/Maheidem/openstyle/pull/446)

#### Other

- (history) Per-language WPM and words share by @Maheidem in [#444](https://github.com/Maheidem/openstyle/pull/444)

### Documentation 📚

- (skills) Add release-end-to-end release runbook by @Maheidem in [#453](https://github.com/Maheidem/openstyle/pull/453)

### Internal Changes 🔧

- (search-hybrid) Make the BM25 ordering assertion unambiguous by @Maheidem in [#451](https://github.com/Maheidem/openstyle/pull/451)
- (server) Stop the model-missing test from starting a real MLX worker by @Maheidem in [#447](https://github.com/Maheidem/openstyle/pull/447)

## 3.1.0-alpha.4

### New Features ✨

#### Meetings

- AI title for new and imported meetings by @Maheidem in [#442](https://github.com/Maheidem/openstyle/pull/442)
- Sub-folders (2 levels) by @Maheidem in [#441](https://github.com/Maheidem/openstyle/pull/441)

### Bug Fixes 🐛

- (release) Unlock the notary keychain in the preflight by @Maheidem in [#439](https://github.com/Maheidem/openstyle/pull/439)

## 3.1.0-alpha.3

### Bug Fixes 🐛

- (meetings) Keep Summary instructions popover inside the window by @Maheidem in [#437](https://github.com/Maheidem/openstyle/pull/437)

### Documentation 📚

- (spec) Update local paths after the dev folder move by @Maheidem in [#438](https://github.com/Maheidem/openstyle/pull/438)

## 3.1.0-alpha.2

### Bug Fixes 🐛

#### Mcp

- Fixed: agent tools now page long lists, and the live transcript cursor no longer skips lines. by @Maheidem in [#435](https://github.com/Maheidem/openstyle/pull/435)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#435](https://github.com/Maheidem/openstyle/pull/435)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#435](https://github.com/Maheidem/openstyle/pull/435)

## 3.1.0-alpha.1

### New Features ✨

#### Electron

- Added: Settings > Agents (MCP) and a one-click "Connect your agent" card in onboarding for Claude Code, pi and Codex. by @Maheidem in [#428](https://github.com/Maheidem/openstyle/pull/428)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#428](https://github.com/Maheidem/openstyle/pull/428)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#428](https://github.com/Maheidem/openstyle/pull/428)

#### Server

- Added: agents can rewrite summaries (old versions kept), fix enhanced transcripts, set attendees, manage open items, rename or delete Ask threads, and change app settings through MCP. by @Maheidem in [#427](https://github.com/Maheidem/openstyle/pull/427)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#427](https://github.com/Maheidem/openstyle/pull/427)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#427](https://github.com/Maheidem/openstyle/pull/427)
- Added: an MCP endpoint so agent tools (Claude Code, pi) can read and change meetings, folders, vocabulary and settings. by @Maheidem in [#426](https://github.com/Maheidem/openstyle/pull/426)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#426](https://github.com/Maheidem/openstyle/pull/426)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#426](https://github.com/Maheidem/openstyle/pull/426)

### Documentation 📚

#### Mcp

- Internal spec only (no user change). by @Maheidem in [#425](https://github.com/Maheidem/openstyle/pull/425)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#425](https://github.com/Maheidem/openstyle/pull/425)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#425](https://github.com/Maheidem/openstyle/pull/425)

#### Other

- (site) Show Openstyle 3.0.0 on the landing page by @Maheidem in [#423](https://github.com/Maheidem/openstyle/pull/423)

### Internal Changes 🔧

#### Mcp

- Added: a README section on how to use Openstyle with an AI agent (MCP). by @Maheidem in [#430](https://github.com/Maheidem/openstyle/pull/430)
- Changed: when Openstyle is not running or agent access is off, the agent now gets a clear message instead of a failed server. by @Maheidem in [#430](https://github.com/Maheidem/openstyle/pull/430)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#430](https://github.com/Maheidem/openstyle/pull/430)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#430](https://github.com/Maheidem/openstyle/pull/430)

#### Other

- (pages) Update Pages actions to v5 by @Maheidem in [#424](https://github.com/Maheidem/openstyle/pull/424)

## 3.0.0

- No documented changes.

## 3.0.0-alpha.2

### New Features ✨

- (meetings) Pause and resume a recording by @Maheidem in [#421](https://github.com/Maheidem/openstyle/pull/421)
- (onboarding) A simple first run that works by @Maheidem in [#422](https://github.com/Maheidem/openstyle/pull/422)

## 3.0.0-alpha.1

### Bug Fixes 🐛

- (meetings) Always use the full pass for a saved meeting by @Maheidem in [#420](https://github.com/Maheidem/openstyle/pull/420)
- Show a clear cue when a selected local model is missing by @Maheidem in [#418](https://github.com/Maheidem/openstyle/pull/418)

### Internal Changes 🔧

- (eval) Live arm for the Eval Lab (live vs full pass) by @Maheidem in [#419](https://github.com/Maheidem/openstyle/pull/419)

## 2.25.0-alpha.18

### New Features ✨

- (chat) D22 Ask tool loop behind chat_engine (P3) by @Maheidem in [#416](https://github.com/Maheidem/openstyle/pull/416)

### Bug Fixes 🐛

- (chat) Research quality — Send fan-out, citations, grouped lists (D21.1) by @Maheidem in [#413](https://github.com/Maheidem/openstyle/pull/413)

### Documentation 📚

- (chat) D22 Ask as a tool loop over a better index by @Maheidem in [#415](https://github.com/Maheidem/openstyle/pull/415)

### Internal Changes 🔧

- (chat-eval) Cloud provider chat model (eval only) by @Maheidem in [#414](https://github.com/Maheidem/openstyle/pull/414)
- (eval) LFM3 study harness (eval only) by @Maheidem in [#417](https://github.com/Maheidem/openstyle/pull/417)

## 2.25.0-alpha.17

### New Features ✨

#### Chat

- Ask research mode (D21) as a LangGraph graph by @Maheidem in [#412](https://github.com/Maheidem/openstyle/pull/412)
- Ask clarifying questions and big-folder synthesis by @Maheidem in [#409](https://github.com/Maheidem/openstyle/pull/409)

### Bug Fixes 🐛

- (meetings) Closed batch stays closed, live chat allows cloud, no raw JSON by @Maheidem in [#410](https://github.com/Maheidem/openstyle/pull/410)

### Documentation 📚

- (spec) Ask research mode D21 + digging eval baseline by @Maheidem in [#411](https://github.com/Maheidem/openstyle/pull/411)

## 2.25.0-alpha.16

### Bug Fixes 🐛

- (chat) Ask synthesis for broad questions by @Maheidem in [#408](https://github.com/Maheidem/openstyle/pull/408)

## 2.25.0-alpha.15

### New Features ✨

- (chat) Ask page, global bubble and folder scope (chat agent P2) by @Maheidem in [#407](https://github.com/Maheidem/openstyle/pull/407)

## 2.25.0-alpha.14

### Bug Fixes 🐛

- (chat) Ask tab follow-ups and thread persistence (P1.2) by @Maheidem in [#405](https://github.com/Maheidem/openstyle/pull/405)

## 2.25.0-alpha.13

### New Features ✨

#### Chat

- P1.1 close remaining Ask bars (Refs #402) by @Maheidem in [#404](https://github.com/Maheidem/openstyle/pull/404)
- Meeting Ask tab (chat agent P1) by @Maheidem in [#401](https://github.com/Maheidem/openstyle/pull/401)

#### Other

- (chat-eval) Chat agent P0 - corpus, harness, retrieval and router arms by @Maheidem in [#400](https://github.com/Maheidem/openstyle/pull/400)
- The default dictation hotkey on macOS is now Control+Alt in hold mode (it was Fn). A hotkey that you saved stays as it is. An install with no saved hotkey now uses Control+Alt. You can change it in Settings, Shortcuts. by @Maheidem in [#397](https://github.com/Maheidem/openstyle/pull/397)

### Documentation 📚

- (spec) Meeting chat agent by @Maheidem in [#399](https://github.com/Maheidem/openstyle/pull/399)

### Internal Changes 🔧

- (chat-eval) Run the P1 eval on an OpenAI-compatible server by @Maheidem in [#403](https://github.com/Maheidem/openstyle/pull/403)
- Shortcuts (say X, write Y) is removed. The words that you saved move to Vocabulary as terms; the "say X" part is dropped. Tone is now Cleanup. The strength cards and the cleanup on/off switch are on the Cleanup page. The tones for Personal, Work, Email and Everything else show only when Advanced mode is on. by @Maheidem in [#398](https://github.com/Maheidem/openstyle/pull/398)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#398](https://github.com/Maheidem/openstyle/pull/398)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#398](https://github.com/Maheidem/openstyle/pull/398)

## 2.25.0-alpha.12

### New Features ✨

#### Pill

- New option, off by default: Show live captions in the recording pill (Settings, Meetings). While a meeting records, the pill shows the last two lines of the live text, like subtitles. It works only with the live transcript on. by @Maheidem in [#395](https://github.com/Maheidem/openstyle/pull/395)
- 🤖 Generated with [Claude Code](https://claude.com/claude-code) by @Maheidem in [#395](https://github.com/Maheidem/openstyle/pull/395)
- https://claude.ai/code/session_01GvDDGT4vkdAZbUZMXdZgFz by @Maheidem in [#395](https://github.com/Maheidem/openstyle/pull/395)

## 2.25.0-alpha.11

### Bug Fixes 🐛

- The live transcript keeps one language and does not read silence. The live chat is saved with the meeting. New option, off by default: Keep the live transcript at Stop (Settings, Meetings), with the mark "From live". by @Maheidem in [#394](https://github.com/Maheidem/openstyle/pull/394)

## 2.25.0-alpha.10

### New Features ✨

- (eval) --task-params for the meeting eval by @Maheidem in [#390](https://github.com/Maheidem/openstyle/pull/390)
- (llm) Built-in local models now run at temperature 0 by default for every stage (Auto). Gold eval on Gemma 4 E2B, 3 runs each: temperature 0 gave 0 hard fails in 6 meeting runs and matched 8 of 13 summary items in every run. The vendor value 1.0 gave hard fails in 4 of 6 runs and matched 6 of 13. A profile that you link keeps its own values. by @Maheidem in [#391](https://github.com/Maheidem/openstyle/pull/391)

## 2.25.0

### New Features ✨

- Built-in local models now run at temperature 0 by default, for every stage (Auto). Gold eval on Gemma 4 E2B, 3 runs each: temperature 0 gave 0 hard fails in 6 meeting runs and matched 8 of 13 summary items in every run. The vendor value 1.0 gave hard fails in 4 of 6 runs and matched 6 of 13 (range 5 to 7). A profile that you link keeps its own values. Thinking profiles keep the vendor temperature.
- Each model has its own profile for each stage. Every built-in model has an Instruct profile and a Thinking profile with checked vendor values. This fixes the failures on long meetings.
- The project page shows an Overview for each folder. Openstyle can suggest the project description from the meetings of the folder.
- The meeting list shows stage counts for each folder. You can run a batch and re-run many meetings at once.
- The meeting pane has a live view. Live transcript and live chat during a recording are experimental and off by default.
- New option, off by default: Keep the live transcript at Stop (Settings, Meetings). When on, the meeting is ready at once after Stop, with the mark "From live". Speaker labels are added next. Re-transcribe runs the full pass. The live chat is saved with the meeting, and you can read it after Stop.
- New option, off by default: Show live captions in the recording pill (Settings, Meetings). While a meeting records, the pill shows the last two lines of the live text, like subtitles. It works only with the live transcript on.
- The default dictation hotkey on macOS is now Control+Alt in hold mode (it was Fn). A hotkey that you saved stays as it is. An install with no saved hotkey now uses Control+Alt. You can change it in Settings, Shortcuts.
- The ASR prompt names the owner and the attendees first. It uses first names by default.
- The Eval Lab runs grids of ASR settings and records each run. New gold keys and a span metric measure the quality of names and terms.
- Shortcuts (say X, write Y) is removed. The words that you saved move to Vocabulary as terms; the "say X" part is dropped. Tone is now Cleanup. The strength cards and the cleanup on/off switch are on the Cleanup page. The tones for Personal, Work, Email and Everything else show only when Advanced mode is on.

### Bug Fixes 🐛

- A summary that the model cuts short no longer fails the whole summary.
- A failed batch run counts as failed, not as done.
- The live transcript keeps one language. It no longer switches between Portuguese and English. It no longer shows invented words in silence.
- The live chat keeps its questions and answers when you click another meeting or change pages.
- The meeting list keeps your last selection when you change pages.
- Speaker and summary output is bounded on your own servers.
- The renderer sends no request before the server port is known.
- Restart to update stays clickable with a long version.

## 2.25.0-alpha.9

### Bug Fixes 🐛

- (summary) A cut answer no longer fails the whole summary by @Maheidem in [#389](https://github.com/Maheidem/openstyle/pull/389)

## 2.25.0-alpha.8

### Internal Changes 🔧

- (models) Update the cloud model line-up by @Maheidem in [#387](https://github.com/Maheidem/openstyle/pull/387)

## 2.25.0-alpha.7

### Bug Fixes 🐛

- (llm) Profiles per model and task, built-in model profiles (long-meeting failures) by @Maheidem in [#385](https://github.com/Maheidem/openstyle/pull/385)
- (meetings) Count a failed batch run as failed, not as done by @Maheidem in [#384](https://github.com/Maheidem/openstyle/pull/384)

## 2.25.0-alpha.6

### Bug Fixes 🐛

- (meetings) Keep the last selection when the user switches pages by @Maheidem in [#383](https://github.com/Maheidem/openstyle/pull/383)

## 2.25.0-alpha.5

### New Features ✨

- (meetings) Live view in the meeting pane (#375) by @Maheidem in [#382](https://github.com/Maheidem/openstyle/pull/382)

## 2.25.0-alpha.4

### New Features ✨

#### Eval

- Measure project memory quality (#370) by @Maheidem in [#371](https://github.com/Maheidem/openstyle/pull/371)
- Lab knob asr_server_model and a Nemotron speech server by @Maheidem in [#366](https://github.com/Maheidem/openstyle/pull/366)

#### Folders

- Project page Overview per folder (#374) by @Maheidem in [#379](https://github.com/Maheidem/openstyle/pull/379)
- Suggest the project description from the folder's meetings by @Maheidem in [#377](https://github.com/Maheidem/openstyle/pull/377)

#### Meetings

- Live transcript and chat during a recording (experimental, default off) by @Maheidem in [#378](https://github.com/Maheidem/openstyle/pull/378)
- Folder stage counts, batch run and multi-select re-run by @Maheidem in [#376](https://github.com/Maheidem/openstyle/pull/376)

#### Other

- (lab) Record the meeting ASR baseline and add a compare verdict (#249) by @Maheidem in [#380](https://github.com/Maheidem/openstyle/pull/380)

## 2.25.0-alpha.3

### New Features ✨

#### Eval

- Gold 3.5/3.6 rules and an attendee-name-form knob by @Maheidem in [#364](https://github.com/Maheidem/openstyle/pull/364)
- Eval Lab — knob grids and an MLflow run ledger (meeting ASR) by @Maheidem in [#363](https://github.com/Maheidem/openstyle/pull/363)

#### Other

- (meeting-eval) Span gold metric and silver-gold pipeline by @Maheidem in [#360](https://github.com/Maheidem/openstyle/pull/360)
- (meetings) First names of attendees in the ASR bias by default by @Maheidem in [#367](https://github.com/Maheidem/openstyle/pull/367)

### Bug Fixes 🐛

- (guard) Allow calls to the owner's oMLX server by @Maheidem in [#365](https://github.com/Maheidem/openstyle/pull/365)
- (release) No SIGPIPE stop in step 7 of the local release by @Maheidem in [#361](https://github.com/Maheidem/openstyle/pull/361)

## 2.25.0-alpha.2

### New Features ✨

- (meetings) Owner and attendee names first in the ASR bias prompt by @Maheidem in [#359](https://github.com/Maheidem/openstyle/pull/359)

### Bug Fixes 🐛

- (electron) No renderer request before the app's own server port is known by @Maheidem in [#357](https://github.com/Maheidem/openstyle/pull/357)

### Internal Changes 🔧

- (release) Local release script for macOS builds by @Maheidem in [#356](https://github.com/Maheidem/openstyle/pull/356)

## 2.25.0-alpha.1

### Bug Fixes 🐛

- (meetings) Bound speaker and summary stage output on own servers by @Maheidem in [#353](https://github.com/Maheidem/openstyle/pull/353)
- (tray) Keep Restart to update clickable with a long version by @Maheidem in [#354](https://github.com/Maheidem/openstyle/pull/354)

### Internal Changes 🔧

- Run a lean pipeline (macOS E2E, no main push, notarize on release only) by @Maheidem in [#351](https://github.com/Maheidem/openstyle/pull/351)

## 2.24.0

### New Features ✨

#### Mlx Llm

- Model pool, Keep ready per task, engine-not-ready state by @Maheidem in [#348](https://github.com/Maheidem/openstyle/pull/348)
- Worker context guard and strict worker version contract by @Maheidem in [#341](https://github.com/Maheidem/openstyle/pull/341)
- Prefix cache for dictation cleanup by @Maheidem in [#339](https://github.com/Maheidem/openstyle/pull/339)
- Worker stats, GPU cap and run-settings spec by @Maheidem in [#337](https://github.com/Maheidem/openstyle/pull/337)
- Add Gemma 4 26B-A4B and Qwen3.8 27B to the catalog by @Maheidem in [#335](https://github.com/Maheidem/openstyle/pull/335)

#### Models

- Show a fit label for each built-in LLM by @Maheidem in [#338](https://github.com/Maheidem/openstyle/pull/338)
- Delete the model in use and show disk use by @Maheidem in [#336](https://github.com/Maheidem/openstyle/pull/336)

#### Other

- (dictation) Staged cleanup pipeline, code stages first by @Maheidem in [#346](https://github.com/Maheidem/openstyle/pull/346)
- (enhance) Split correctChunk into focused stages by @Maheidem in [#344](https://github.com/Maheidem/openstyle/pull/344)
- (llm) Keep each LLM call inside the context window by @Maheidem in [#340](https://github.com/Maheidem/openstyle/pull/340)
- (summarize) Split Summarize into narrow stage calls by @Maheidem in [#345](https://github.com/Maheidem/openstyle/pull/345)
- (updater) Stable and Dev update channels by @Maheidem in [#349](https://github.com/Maheidem/openstyle/pull/349)

### Bug Fixes 🐛

- (meeting-eval) Rebuild the blind judge harness after the owner review by @Maheidem in [#343](https://github.com/Maheidem/openstyle/pull/343)

### Documentation 📚

- (agents) LLM design ethos, specialization over over-prompting by @Maheidem in [#342](https://github.com/Maheidem/openstyle/pull/342)

### Internal Changes 🔧

- (app-check) Hold the GPU lock only for the model steps by @Maheidem in [#347](https://github.com/Maheidem/openstyle/pull/347)

## 2.23.0

### New Features ✨

- (dx) One-command Openstyle Dev build next to the installed app by @Maheidem in [#321](https://github.com/Maheidem/openstyle/pull/321)
- (eval) HF cache and out dir out of /tmp; meeting-eval skill by @Maheidem in [#330](https://github.com/Maheidem/openstyle/pull/330)
- (meeting-eval) Audio second opinion for Enhance corrections (experiment) by @Maheidem in [#320](https://github.com/Maheidem/openstyle/pull/320)
- (meetings) Folder colors by @Maheidem in [#323](https://github.com/Maheidem/openstyle/pull/323)
- (release) Developer ID signing and notarization for macOS by @Maheidem in [#313](https://github.com/Maheidem/openstyle/pull/313)
- (tray) Menu bar popover with live status and meeting control by @Maheidem in [#318](https://github.com/Maheidem/openstyle/pull/318)
- Project memory on by default, require macOS 14 by @Maheidem in [#332](https://github.com/Maheidem/openstyle/pull/332)
- Nemotron 3.5 Bolt E4B as an optional local LLM by @Maheidem in [#324](https://github.com/Maheidem/openstyle/pull/324)

### Bug Fixes 🐛

- (meetings) Retention sweep never deletes eval gold meetings by @Maheidem in [#329](https://github.com/Maheidem/openstyle/pull/329)

### Documentation 📚

- (skills) Dev:install proven runs and signing traps by @Maheidem in [#322](https://github.com/Maheidem/openstyle/pull/322)

### Internal Changes 🔧

- (bench) Overnight model sweep tooling by @Maheidem in [#325](https://github.com/Maheidem/openstyle/pull/325)
- (skills) App-check and model-catalog skills by @Maheidem in [#328](https://github.com/Maheidem/openstyle/pull/328)

## 2.22.0

### Improvements ⚡

- Enhance gives better results with the built-in Gemma 4 models. Corrections no longer add grammar words or change your wording ("gonna" stays "gonna"), and they add fewer errors to the transcript. Suggested tags are short topic names. Speakers stay unnamed when the meeting gives no name. The summary no longer repeats an action item as a decision (#211).
- History shows the built-in models by name, for example "Qwen3 Fast · Gemma 4 E2B" (#309).
- When Speakers skips a step, the Enhance progress shows the reason, not "An unknown error occurred" (#300).

### Bug Fixes 🐛

- Enhance works with your own llama.cpp server and Gemma 4. Before, every correction ended with "The model reached its output limit", because the model wrote hidden reasoning instead of an answer (#312).
- A reply that repeats the other person's words ("Yes, we can ship it on Friday.") is no longer hidden from the transcript, Enhance, Summary or export (#304).
- The pill closes with its animation when a meeting stops. Cards and buttons look the same across the app in light and dark mode (#288).

## 2.21.2

### Improvements ⚡

- Meeting search now also finds words in a meeting's title, tags and summary. A click on a result opens the meeting at the matching part of the transcript (#286).
- When you delete the search model, Openstyle also removes its search index (#286).

### Bug Fixes 🐛

- Short replies in meetings, such as "Yes." or "Okay.", now get a speaker instead of "UNIDENTIFIED" (#259).
- Meeting summaries no longer give action items to a guessed person from the invitee list. The owner is the speaker label ("Me", "Them 2") or the name that you confirmed in Speakers (#273).
- The history date filter is faster (#286).

## 2.21.1

### Bug Fixes 🐛

- In dark mode, the bar with the Transcript and Summary tabs, Enhanced and Copy transcript no longer shows a darker strip, and its buttons no longer stick out of it (#267).
- A finished meeting no longer shows an empty toolbar row: the "…" menu sits with the other icons next to the title (#267).
- The calendar chip shows the time and the number of attendees, so the language and status stay on the same row with a long event title. The full title is in the chip's popover (#267).

## 2.21.0

### New Features ✨

- Search your meetings by meaning. Download EmbeddingGemma 2 in Settings > Models, then use the search box at the top of the Meetings page. It searches inside the selected folder and runs on your Mac (#250).
- A clear cue while a meeting records: the pill shows a red dot, the elapsed time and Stop, and the tray icon turns red (#254).

### Improvements ⚡

- A cleaner meeting page. The meeting list and the meeting detail scroll on their own. The header has one row for the date, folder, calendar event, language and status. Tags fit in one line with a "+N" chip. The actions sit in one toolbar with a "…" menu, and the Transcript and Summary tabs stay at the top while you scroll (#263).
- The Enhance progress card is one short line ("Reading chunk 3 of 14 · 11%"), and the Cancel button always fits (#263).
- A meeting that waits for the AI model shows "Queued" instead of "Enhancing 0%" (#261).
- The built-in AI and search models answer faster: each request no longer waits about 4 seconds for a connection (#250).
- Openstyle is now built for Mac only.

### Bug Fixes 🐛

- With the built-in Gemma model, a meeting summary no longer fails with "The model reached its output limit". If an answer is still cut, Openstyle keeps the complete part as a partial summary and shows a notice (#258).
- A meeting with enhanced text and a missing or partial summary now shows "Enhanced" instead of "Transcribed" (#258).

## 2.20.0

### New Features ✨

- Meeting folders now give context to the AI. The folder name and description help Enhance name the speakers and suggest tags. The summary does not use the folder text (#239).
- A built-in on-device embedding model, EmbeddingGemma 2. Download it in Settings > Models. It runs on your Mac and prepares the coming local search (#242).

### Improvements ⚡

- The Enhance card shows the step that runs now: "Reading chunk N of M…", "Finding speakers…", "Summarizing…", "Saving…" and "Suggesting tags…". The progress bar shows a percent and does not go back (#248).
- In the Meetings list, a meeting with a running job shows a badge with the job and its percent, for example "Summarizing 63%" (#248).

### Bug Fixes 🐛

- With the built-in Gemma model, a long meeting summary no longer repeats one line until it stops with an error. The summary lists now have a maximum size, and duplicate items are removed (#246).
- After an Enhance and Summary run, the meeting page shows the enhanced text at once, with no reload (#248).
- In the tag editor, the line under the add field stays visible when the list of existing tags is long (#238).

## 2.19.0

### New Features ✨

- Openstyle can now run its AI model on your Mac, with no setup and no account. Go to Settings > Models and download Gemma 4 E2B (recommended) or Gemma 4 E4B under the on-device AI models. Text cleanup, meeting Enhance and meeting summaries then run on your Mac (#228).
- Meeting folders. Create a folder with a name and a description, then move meetings into it or out of it. Filter the Meetings list by folder. A new recording goes into the selected folder. You can rename a folder, and you can delete a folder when it is empty (#230).
- Meeting tags. Enhance suggests up to 5 tags for a meeting and uses your existing tags first. Add or remove tags in the meeting header. You can also add tags by hand without an AI model (#231).

### Improvements ⚡

- Before transcription, Openstyle finds the parts of a meeting that have no speech and does not send them to the voice model. Near-silent audio and background noise no longer become invented text (#227).
- The voice model no longer repeats one word thousands of times on quiet audio. Openstyle stops the repetition and transcribes that part once more. Normal speech gives the same text as before (#226).
- When a word or a short phrase repeats many times in one transcript line, Openstyle keeps only the first one (#224).
- After the update, Openstyle downloads the new on-device model runtime one time.

### Bug Fixes 🐛

- Meetings with a voice model and no AI model no longer show errors after transcription. Enhance and Summary are off, with the hint "Add an AI model in Settings > Models to use Enhance and Summary." (#229).

### Known issues 🐞

- On a first install, macOS warns about an unidentified developer. Right-click Openstyle and select Open once. Apple has not notarized Openstyle.

## 2.18.0

### New Features ✨

#### Llm

- Opt-in MLflow tracing of workflow runs (WP8) by @Maheidem in [#215](https://github.com/Maheidem/openstyle/pull/215)
- Node:sqlite checkpoint saver (WP4) by @Maheidem in [#201](https://github.com/Maheidem/openstyle/pull/201)
- Gateway, model profiles and typed errors (WP3) by @Maheidem in [#199](https://github.com/Maheidem/openstyle/pull/199)
- Migration 40 with the scope-generic LLM run and call record by @Maheidem in [#195](https://github.com/Maheidem/openstyle/pull/195)

#### Meetings

- LLM inspector in advanced mode (WP7) by @Maheidem in [#213](https://github.com/Maheidem/openstyle/pull/213)
- Enhance runner, route and renderer switch, old path removed (WP5b) by @Maheidem in [#207](https://github.com/Maheidem/openstyle/pull/207)
- Structured summarize node (WP6) by @Maheidem in [#205](https://github.com/Maheidem/openstyle/pull/205)
- Enhance workflow graph, callUnit and nodes (WP5a) by @Maheidem in [#203](https://github.com/Maheidem/openstyle/pull/203)

### Bug Fixes 🐛

- (meetings) Meeting list shows the new status after a run by @Maheidem in [#221](https://github.com/Maheidem/openstyle/pull/221)

### Documentation 📚

- (meetings) Enhance v3 council round and record (WP10b) by @Maheidem in [#210](https://github.com/Maheidem/openstyle/pull/210)
- (spec) Meeting Enhance v3 agentic workflow by @Maheidem in [#186](https://github.com/Maheidem/openstyle/pull/186)

### Internal Changes 🔧

#### Meetings

- Enhance v3 E2E specs and whole-feature proofs (WP9) by @Maheidem in [#217](https://github.com/Maheidem/openstyle/pull/217)
- Enhance benchmark harness and old-path baseline by @Maheidem in [#197](https://github.com/Maheidem/openstyle/pull/197)

#### Other

- Enhance v3 close-out (WP11) by @Maheidem in [#220](https://github.com/Maheidem/openstyle/pull/220)
- Upgrade the Vercel AI SDK to v7 with no behavior change by @Maheidem in [#193](https://github.com/Maheidem/openstyle/pull/193)
- Remove the Remix feature by @Maheidem in [#191](https://github.com/Maheidem/openstyle/pull/191)
- Raise the WIP limit to 4 for the Enhance v3 build by @Maheidem in [#189](https://github.com/Maheidem/openstyle/pull/189)

## 2.17.2

### Bug Fixes 🐛

- Meetings with a Bluetooth headset: when your sound goes to the headset and the meeting microphone is "System default", Openstyle no longer records with the headset microphone that macOS selects for a short time. It uses your usual microphone. The record card shows the microphone and the output, and Openstyle asks you to confirm them when they are not the same as in your last meeting (#169).
- The system audio of a meeting now records at the correct speed when a Bluetooth headset is in call mode (#170).
- When the system audio track of a meeting does not have the same length as the microphone track, the meeting page tells you. When the length matches a known sample-rate error, Openstyle corrects the speed when it transcribes the meeting and keeps the original file (#170).
- Two fast clicks on Start no longer start two recordings.

### Known issues 🐞

- On a first install, macOS warns about an unidentified developer. Right-click Openstyle and select Open once. Apple has not notarized Openstyle.

## 2.17.1

### Bug Fixes 🐛

- Meetings now shows on a new install. Before, the Meetings page and the "Start meeting recording" menu item stayed hidden, also with advanced mode on. When you open Meetings for the first time, macOS can ask for Screen & System Audio Recording access.

### Known issues 🐞

- If macOS sends your sound to a Bluetooth headset, it can make the headset microphone the temporary input. A meeting with "System default" as its microphone then records with the headset microphone, and the system audio of the meeting is damaged (#169, #170). Until the fix, choose your microphone by name in the meeting microphone setting.
- On a first install, macOS warns about an unidentified developer. Right-click Openstyle and select Open once. Apple has not notarized Openstyle.

## 2.17.0

### New Features ✨

- On the Speakers screen of a meeting that is linked to a calendar event, the name box of each speaker suggests the event's attendee names. Pick a name or type one. Openstyle shows names only, never email addresses.

### Known issues 🐞

- If macOS sends your sound to a Bluetooth headset, it can make the headset microphone the temporary input. A meeting with "System default" as its microphone then records with the headset microphone, and the system audio of the meeting is damaged (#169, #170). Until the fix, choose your microphone by name in the meeting microphone setting.
- On a first install, macOS warns about an unidentified developer. Right-click Openstyle and select Open once. Apple has not notarized Openstyle.

## 2.16.0

### New Features ✨

- Meetings can link to your calendar. Turn on Settings > Meetings > "Use my calendar". macOS asks once for Calendars access. Openstyle only reads your calendar. It never writes to it.
- When you start a meeting recording, Openstyle links the calendar event that runs now. The meeting gets the event title, the attendees and the meeting link. On the meeting screen you can change the event or unlink it.
- For a linked meeting, the invitee list fixes the spelling of speaker names that people say in the meeting. It never gives a name that nobody said.

### Improvements ⚡

- More of the app is translated into all 8 languages: Help, Dictionary, Vocabulary, Models, the Network settings, the pill status and error messages, Remix, the tutorial demo, and the screen-reader labels and tooltips.
- History and Meetings show dates and times in the app language. The calendar loads its language only when you open it.
- Small section labels have better contrast in light mode and in dark mode.

### Bug Fixes 🐛

- On a new install, opening Settings no longer asks for Microphone access.
- History shows "Yesterday" correctly after a spring clock change.

### Known issues 🐞

- On a first install, macOS warns about an unidentified developer. Right-click Openstyle and select Open once, or use System Settings > Privacy & Security > Open Anyway. Apple has not notarized Openstyle.
- When you paste a long invite list into a meeting's context, some parts of the meeting cleanup can fail and speaker names can be lost (#163).

## 2.15.2

### Bug Fixes 🐛

- A meeting no longer slows down a dictation that uses a local MLX model. The meeting now waits while you dictate. Cancel works while the meeting waits.

### Improvements ⚡

- This is the second release signed with the fixed certificate. If you update from 2.15.1, macOS keeps your Privacy permissions and shows no new dialogs. If you update from 2.15.0 or older, macOS asks once.

## 2.15.1

### Improvements ⚡

- Openstyle is now signed with a fixed certificate. After this update, macOS asks once more for some permissions (Microphone, Accessibility, Input Monitoring, System Audio Recording). Later updates keep them.

### Known issues 🐞

- On a first install, macOS still warns about an unidentified developer. Use right-click > Open once. The app is not yet notarized by Apple.

## 2.15.0

### New Features ✨

- Updates are now smaller. Openstyle downloads only the parts that changed (about 14 MB instead of about 133 MB). If anything goes wrong, it downloads the full update instead. Old update downloads are cleaned up.
- Meeting recording now captures your microphone and the system audio together in one native helper, on one clock. If the helper cannot start, Openstyle uses the previous method.

### Improvements ⚡

- The local server runs in its own process. It restarts by itself after a crash.
- Hotkeys: the key listener sends far fewer events. It recovers by itself after a failure.
- History search is faster for large histories.

### Known issues 🐞

- After an update, macOS can still ask again for some permissions. The app is not yet signed with a Developer ID.

## 2.14.2

### Improvements ⚡

- When a meeting has invitee names in its context field, Openstyle gives those names to the transcription model first. Names of people and companies are spelled correctly more often. If your vocabulary already has a term with a different case, such as "ecoATM", the vocabulary spelling is used.

### Bug Fixes 🐛

- Silent parts of your microphone track no longer show a false "Okay." or "Yeah." in the meeting transcript. Openstyle does not send these parts to the transcription model.

## 2.14.1

### Bug Fixes 🐛

- In Portuguese meetings, a short tag question such as "sabe?", "tá?" or "né?" no longer starts a new speaker part. The rest of the sentence stays with the person who says it.
- When a split gives two neighboring parts the same speaker, the parts are joined again into one.

## 2.14.0

### Improvements ⚡

- Speaker detection is now on by default for meetings. To turn it off, use the speakers switch in the Meetings settings.
- Speaker detection now runs before transcription. Each part of the transcript belongs to one speaker, so a reply or a question from another person gets its own label.
- On Apple silicon, when a speaker changes in the middle of a part, Openstyle finds the word times and splits the text at the end of a sentence. No words are lost at the split, and the punctuation stays.
  - This uses a word timing model (about 1.2 GB). Openstyle downloads it in the background the first time you transcribe a meeting with speaker detection on. Models > Meeting transcription shows its status.
  - Until the download is done, meetings use the previous method.
  - Everything runs on your Mac.
- Meetings transcribe the microphone and the system audio at the same time, in two parallel lanes.
- New setting in the Meetings settings: "Use previous text as context". It can fix technical terms, but it can also change names, so it is off by default.

### Known issues 🐞

- In Portuguese, a short tag question such as "sabe?" or "tá?" can start a new speaker part too early. A fix is planned for the next version.

### Upgrade notes 📌

- The app adds one table to its database to store the speaker turns of each meeting.

## 2.13.0

### Improvements ⚡

- Meetings can use a different transcription model from dictation. Select it in Models > Meeting transcription. The default is Same as dictation. The list shows only models that can transcribe.
- Auto Enhance cleans up a meeting transcript right after it is ready. Turn it on with the new Auto Enhance switch in the Meetings settings. It is off by default.
  - Auto Enhance runs as its own step. You can read the transcript while it runs. A progress bar shows the parts that are done, and Cancel stops it.
  - When the step ends, the enhanced text shows without a reload.
- After your first finished meeting, Openstyle asks one time if you want auto Enhance. The question names your default LLM and tells you where it runs: on your Mac, on your own server, or in the cloud. New users see the same question in the setup steps when Meetings is on.
- The meeting summary uses the enhanced text when a segment has it.

### Bug Fixes 🐛

- Enhance no longer fails on a long transcript. Before, the app sent a whole meeting to the LLM in one request, and the answer could stop at the model's output limit. Now the app sends smaller parts, so the progress shows a real count.
- Retry failed uses your current model when the model that the meeting used is gone. Before, meetings from before 2.12.0 could fail with "No API key configured", or use an old server setting.
- Deleting a meeting stops its Enhance step.
- A Cancel during speaker detection also stops the auto Enhance that comes after it.
- When a meeting is busy, the message names the step that runs, for example "Enhance is already running".
- Identify speakers is off while another meeting step runs.

## 2.12.1

### Bug Fixes 🐛

- Add Whisper models from Hugging Face that do not include the processor files, for example mlx-community/whisper-large-v3-turbo-8bit. Before, the app blocked these models. Now the app adds the standard Whisper tokenizer files from the official OpenAI repo of the same type. The add dialog says "Uses the standard Whisper tokenizer".
- The app checks that the added files match the model before it uses them. Whisper models of other types stay blocked.

## 2.12.0

### Improvements ⚡

- The model pickers now group models by who runs them:
  - Built into Openstyle: models that Openstyle downloads and runs on your Mac.
  - Your own server: oMLX, LM Studio, vLLM or any OpenAI-compatible server that you run.
  - Cloud provider: OpenAI, Groq, Deepgram, ElevenLabs and other services that use an API key.
- AI cleanup, Remix and the meeting tasks use the same groups. They show only Your own server and Cloud provider, because Openstyle has no built-in text model.
- You add each server one time, in one place. All tasks use the same list of servers.
- The server list shows only the models that fit the task. For transcription, it shows speech-to-text models. Select Show all models to see the other models. For oMLX, the app reads the model type from the server.
- If your transcription model cannot transcribe, for example a text-to-speech model, the app shows a warning.

### Changes 🔁

- The Cloud provider list no longer has a server address field. Add a server in Your own server.

### Upgrade notes 📌

- The app moves your server settings to the new server list one time. If you set one server in more than one place, it becomes one entry. Your selected models do not change.
- This change is one way. If you go back to 2.11 or older, select your server models again.

## 2.11.2

### Bug Fixes 🐛

- Show the real download size of the built-in MLX models. Qwen3 Fast is 1.0 GB, not 650 MB. Qwen3 Pro is 2.5 GB, not 1.8 GB. The onboarding and the Models page now show these sizes.

## 2.11.1

### Improvements ⚡

- Automatic updates now download a new version in the background. When the download is ready, select Restart & Update to install it. To stop this, turn off Automatic updates in Settings.

### Bug Fixes 🐛

- Fix custom Whisper models that downloaded but could not transcribe. Many Whisper repos on Hugging Face, for example whisper-large-v3-turbo and whisper-small-mlx, do not include the processor files that the speech engine needs. The app now finds this before the download and blocks the model.
- The app now checks the files that each supported model type needs: Whisper, Qwen3-ASR and SenseVoice.

### Notes 📌

- If you use 2.11.0 or older, open the Openstyle window and select Download Update one time. From 2.11.1, the download starts automatically.
- If you added a custom Whisper model that does not transcribe, delete it. Then add a repo that includes the processor files, for example mlx-community/whisper-base-asr-fp16.

## 2.11.0

### New Features ✨

- Add your own local MLX speech model from Hugging Face. Open Models, go to the on-device list and select Add model. This works on Apple Silicon Macs only.
- Search for a model, or paste a Hugging Face link or a name like `org/model`.
- The app checks the model before it downloads anything. It shows the model type and size, or the reason why the model is blocked.
- Supported model types in this version: Qwen3-ASR, SenseVoice, Parakeet and Whisper.
- The app blocks models that need a Hugging Face login, models that include their own code files, unsupported or non-speech models, models larger than 8 GB, and models larger than your free disk space.
- A custom model shows a Custom badge. You can download, cancel, retry, select and delete it like a built-in model. Settings > Data counts its disk space.
- The built-in model list and onboarding do not change.

### Security 🔒

- The app checks the model files on disk after the download and before it starts the model. If it finds code files, it removes the download and shows an error.
- The app accepts only links to huggingface.co.

### Known Limits ⚠️

- Search depends on Hugging Face. If Hugging Face is slow, search can fail. Try again, or paste the link.
- If you delete your default custom model, select a new model.
- If you go back to an older version while a custom model is your default, select a model again.

### Internal 🔧

- Add the `custom_mlx_models` table (database schema version 35).

## 2.10.0

### Improvements ⚡

- Upgrade the local MLX speech engine to mlx-audio 0.5.7, transformers 5.18, huggingface_hub 1.33 and pyinstaller 6.22.3. mlx stays at 0.32.3 and is now pinned. The old transformers pin below 5.13 is removed, because the upstream fix (ml-explore/mlx-lm#1465) is released.
- Local MLX transcription is a little faster. In our test on an Apple Silicon Mac, Qwen3-ASR 0.6B was about 15% faster on a 3-minute clip (2.7 s to 2.3 s). Parakeet TDT 0.6B v3 was also faster in each paired test.
- Qwen3-ASR gave fewer errors on our Portuguese test clip in local builds. We did not confirm this in the published worker.
- Qwen3-ASR uses about 6% less memory.
- If you use a local MLX model, the app downloads the new worker one time after the update.

### Bug Fixes 🐛

- Fix a model download that did nothing. This happened when the model weights were already in the cache but the MLX runtime was missing. The status stayed "not downloaded". The download now installs the runtime.
- Fix the MLX worker error "unrecognized arguments". The worker logged it at each start.

### Removed 🗑️

- Remove the Docker server image (`ghcr.io/maheidem/openstyle-server`) and its CI build. The desktop app still runs its local server as before.

### Internal 🔧

- The MLX worker build now starts from a clean environment each time, so old package versions cannot stay in the worker.

## 2.9.0

### Bug Fixes 🐛

- Fix a stream that fails at start. The app now shows the real error from the provider. Before, it showed an internal "ReferenceError" message.
- Fix upstream stream errors during dictation. A failed connection or reconnect now sends an error message to the app.
- Fix streamed audio chunks that could arrive out of order.
- Fix Remix. The app now checks the model that the call really uses before it starts.
- Fix preset `top_p` values. They now reach cloud providers.
- Fix the meeting summary. It now stops at the job deadline.
- Fix a speaker merge that resolves to the same speaker. The server now rejects it.
- Fix the selection in the Meetings list after you delete a meeting. The app now resets it.
- Fix the sound setting. The recording pill now receives changes to it.
- Fix the Home and End keys in the tone cards. They now select and focus the first or last card.
- Fix macOS hotkeys that use more than one key. The app cut the first two characters of the key name on key release, so these hotkeys never released.
- Fix the new preset editor. It now keeps your draft and re-seeds only when the value changes.
- Fix the concurrency of the LLM lane. It now follows the provider "local" setting and not the host name. A local engine on a VPN or MagicDNS host keeps one slot.
- Fix quit. The Remix and language key listeners now stop when the app quits.
- Fix shutdown on SIGINT and SIGTERM. The server now closes the database, and the app stops its child servers.
- Fix the packaged app. A stray root file no longer goes into it.
- Fix extra history stats requests. The History page no longer fetches stats on each keystroke.

### Internal 🔧

- Split large pages (Meetings, History, Onboarding, Pill) and the main-process IPC handlers into smaller modules and hooks.
- Share more code between the Remix lanes, the meeting jobs (one job registry), the speaker labels and the stream protocol types.
- Infer API response types from the typed client. Derive `Window.api` from the preload object.
- Remove dead code: unused exports, CSS rules, locale keys, dependencies, the mic listener sources and the React Native skill pack.
- Add type checks for the test files, a check that preload channels match the main handlers, and test helpers (WAV builder, versioned database).
- Add a shared tsconfig base, a pnpm catalog and a pinned `@types/node`. Pin Node 22.
- Run the validations, stt and Electron unit tests in CI. Share the CI setup steps in one composite action.
- Rewrite code comments in simplified technical English.

## 2.8.1

### Bug Fixes 🐛

- Wire the meeting enhance timeout and report failed enhance passes honestly by @Maheidem in [2aed8668](https://github.com/Maheidem/openstyle/commit/2aed86681ae78d63a99470393902dd9f79568113)

## 2.8.0

### New Features ✨

- Manage LLM parameter presets — edit params, rename, duplicate and delete; deleting a preset reverts the tasks using it to Auto
- Configurable meeting summarization timeout (Settings → Data, 30–3600 s, default raised 60 s → 600 s) to cover slow local models
- Separate configurable timeout for meeting enhance — **landed unwired; it was not user-configurable in this release**, see Bug Fixes
- Resource-aware LLM lane — one worker slot per endpoint, interactive dictation cleanup never queues behind a background summary
- Meetings summarize is now a cancellable background job with queued/running progress in the app

### Bug Fixes 🐛

- Fix blank window after a hard reload of a deep route (`/settings/models` and friends) — renderer assets are now root-absolute, with a CI guard to keep them that way
- Fix streaming dictation being invisible to the job arbitration lease, letting meeting jobs collide with live dictation
- Fix `/enhance` checking the meeting job slot without claiming it, which allowed two concurrent enhances of the same meeting
- Fix a parameter preset's `timeout` key being silently inert — it reached the provider request body but never the client-side abort
- Fix the timeout settings field persisting every intermediate keystroke, so a summarize started mid-edit inherited a partial value
- Fix the meeting enhance timeout being a phantom setting: `meeting_enhance_timeout_seconds` shipped with a validator, bounds and default (600 s) but nothing read it — no settings key, no route branch, no Settings row, and the resolver kept returning a hard-coded 60 s. Every enhance chunk of a slow local model timed out 60 s apart. It is now wired end to end (Settings → Data row beside the summarize timeout, same 30–3600 s bounds) and reaches the abort window of each call
- Fix Enhance reporting a wholly failed pass as "No segments needed correction": a pass where every chunk failed now fails loudly with the cause (timeout / unreadable reply / model unreachable) and a retry, a partial pass says it is partial, and nothing is written in either case


### New Features ✨

- Lean wins — 4× smaller downloads, cancellable jobs, streaming imports by @Maheidem in [#13](https://github.com/Maheidem/openstyle/pull/13)

## 2.6.0

### New Features ✨

- (meetings) Import audio recordings as meetings by @Maheidem in [#11](https://github.com/Maheidem/openstyle/pull/11)

## 2.5.0

### New Features ✨

- (import) Import Audio — bundled ffmpeg, /api/transcribe/file, Import screen by @Maheidem in [#9](https://github.com/Maheidem/openstyle/pull/9)

### Documentation 📚

- Refresh AGENTS.md for post-2.3.0 (meetings, task profiles, plugin removal) by @Maheidem in [18584939](https://github.com/Maheidem/openstyle/commit/1858493951f6fd218c35ec9d7f09290889087d27)

## 2.4.0

### New Features ✨

#### Meetings

- Speaker naming with context-driven suggestions and merge (+ per-meeting context field) by @Maheidem in [9db04b73](https://github.com/Maheidem/openstyle/commit/9db04b73118287cef2cb67ae8f20cb19772ffa4e)
- Transcription quality package — vocab-leak filter, meeting language resolution, segment merging, LLM enhance by @Maheidem in [96eba47f](https://github.com/Maheidem/openstyle/commit/96eba47f34cf2b650fb6eed89b7cd54e78ca8f76)

#### Other

- (dictation) Per-language dictation hotkeys with pinned language and cleanup hint by @Maheidem in [9589a32b](https://github.com/Maheidem/openstyle/commit/9589a32b01628c0ea5126813e47dfd63b521e2ec)
- (llm) Per-task profiles and parameter presets with raw JSON editing by @Maheidem in [79e6c49a](https://github.com/Maheidem/openstyle/commit/79e6c49a7b0d49ad2c38e6f1a22cb7e30b415935)

### Bug Fixes 🐛

#### Meetings

- Flexible speaker-label column and clarify global summary-instructions popover by @Maheidem in [763f8c82](https://github.com/Maheidem/openstyle/commit/763f8c829d7c6e5a16b4dd2e8b63599efda01f2d)
- Require self-identifying evidence for speaker-name suggestions by @Maheidem in [72266a81](https://github.com/Maheidem/openstyle/commit/72266a817cbb41b9c8217ed6b4ee0ba20b061d44)
- Refresh transcript markdown after standalone diarize/enhance by @Maheidem in [411d409c](https://github.com/Maheidem/openstyle/commit/411d409cbbd19e4f059052bb51d97146fd197dbd)
- Raise summary output budget so map/reduce calls aren't truncated by @Maheidem in [5abf0947](https://github.com/Maheidem/openstyle/commit/5abf09474a75ab6773e9f0fdb5762210d165f388)
- Dev-mode diarization resolver always took packaged branch by @Maheidem in [de9928ea](https://github.com/Maheidem/openstyle/commit/de9928ea8fb8e00ce34f981b9fe35180229acb44)
- Stop stale empty transcript cache after re-transcribe by @Maheidem in [4aeb0089](https://github.com/Maheidem/openstyle/commit/4aeb00897f24a27cbcbdee64387cffbf2d0dbdc7)

#### Other

- (dictation) Strip vocabulary-prompt echoes from dictation output (shared leak filter) by @Maheidem in [a65a67fa](https://github.com/Maheidem/openstyle/commit/a65a67fae97d9fbf78c5c7a97374b7552d324a92)
- (llm) Use repetition_penalty in built-in presets and add read-time fallback for legacy sampling settings by @Maheidem in [08c10213](https://github.com/Maheidem/openstyle/commit/08c102133e2059bcb1b4fd2149f652e4a45204b3)

### Documentation 📚

- Fix leak-span enumeration in transcription-quality acceptance results by @Maheidem in [cd5c7293](https://github.com/Maheidem/openstyle/commit/cd5c72933083bf2d275947643641dd8f88a5ff32)
- Record real-audio acceptance results for transcription-quality by @Maheidem in [b9b5403d](https://github.com/Maheidem/openstyle/commit/b9b5403db4f80c763874a379fbb6d40e50cb60eb)
- Add post-2.3.0 roadmap research report by @Maheidem in [af1694ac](https://github.com/Maheidem/openstyle/commit/af1694ac23b5ad910610017c52fb9c7daacc71a6)

## 2.3.0

### New Features ✨

- (ui) Full reskin to the new minimal design system by @Maheidem in [fe6eac15](https://github.com/Maheidem/openstyle/commit/fe6eac15eec00aa76a33375d90b199ddae1bfce9)

### Bug Fixes 🐛

#### Ui

- Compact meetings rail per mockup (master-detail polish) by @Maheidem in [690b3a80](https://github.com/Maheidem/openstyle/commit/690b3a802595e12d3e9c4a91717d5a37fbf8e670)
- Converge reskin to approved mockup (titles, widths, eyebrows, help blocks, master-detail meetings, new brand mark and app icon) by @Maheidem in [f9f57cb9](https://github.com/Maheidem/openstyle/commit/f9f57cb96bc2bfde4bc3b0f67d9eb12f2f3b0dad)

#### Other

- (settings) Surface system-audio permission in Settings and prune unused Info.plist usage keys by @Maheidem in [7df8c16a](https://github.com/Maheidem/openstyle/commit/7df8c16a737c590f4f729345a952be53c611189b)

## 2.2.0

### New Features ✨

- (meetings) Standalone speaker identification without re-transcription by @Maheidem in [871d6fcf](https://github.com/Maheidem/openstyle/commit/871d6fcfab47e3eff20f0464cc200c075660aa11)

## 2.1.1

### Bug Fixes 🐛

- (ci) Require fluidaudio-diarize binary and select Swift 6 toolchain on macOS build by @Maheidem in [ba3f4a6f](https://github.com/Maheidem/openstyle/commit/ba3f4a6f985233d079902c60ebcb582cd59c69a1)

## 2.1.0

### New Features ✨

- (meetings) Optional speaker diarization for meeting mode (FluidAudio, pre-bundled models) by @Maheidem in [3eea518d](https://github.com/Maheidem/openstyle/commit/3eea518d9eee29c98c9eaa96a052393e64c6ebdc)

## 2.0.0

### Breaking Changes 🛠

- (electron) Remove plugin functionality by @Maheidem in [6211514b](https://github.com/Maheidem/openstyle/commit/6211514b52819b65c794453fa64acedc9194e406)

### New Features ✨

- (meetings) Add rename, summary instructions, and reveal-in-Finder by @Maheidem in [fbaa730f](https://github.com/Maheidem/openstyle/commit/fbaa730f7e9ea3bf00c465054811719770c785a4)

## 1.2.0

### New Features ✨

- (electron) Self-hosted macOS updater, replacing Squirrel.Mac install path by @Maheidem in [f8ca7da2](https://github.com/Maheidem/openstyle/commit/f8ca7da294c39239b2529f3db69b5a85f5f0684f)

### Documentation 📚

- Promote automated release train, demote manual publish to fallback by @Maheidem in [9effc4c5](https://github.com/Maheidem/openstyle/commit/9effc4c5586f5815d8975a786c323ab4fc86542b)

## 1.1.1

### Documentation 📚

- Add release skill and AGENTS.md pointer by @Maheidem in [2b468a5e](https://github.com/Maheidem/openstyle/commit/2b468a5eb312762bc569c8e3ef9a639100c422c2)

## 1.1.0

### New Features ✨

- (meetings) Add Meeting Mode v1 — record, transcribe, and summarize meetings by @Maheidem in [cc865784](https://github.com/Maheidem/openstyle/commit/cc865784d1e026b0c747547339cfdabb38fec4a3)

### Bug Fixes 🐛

#### Updater

- Route all update affordances to the releases page; correct auto-update copy by @Maheidem in [3fe7c6e5](https://github.com/Maheidem/openstyle/commit/3fe7c6e53c90e0c062d3e8b2b219c9ac650c64da)
- Stop attempting ad-hoc-signed auto-installs; notify and open the releases page instead by @Maheidem in [faf6bcbd](https://github.com/Maheidem/openstyle/commit/faf6bcbdc8e19fdd661b1592b21940aabe2441b3)

#### Other

- (electron) Compile macos-system-audio with a 14.2 deployment target by @Maheidem in [3b8260f6](https://github.com/Maheidem/openstyle/commit/3b8260f6d4751eabad8348507b96bc4a1d0554fa)

### Internal Changes 🔧

- (electron) Drop dead devDependencies and nested workspace src from app.asar; point worker fallback at 1.0.1 by @Maheidem in [11d22a3b](https://github.com/Maheidem/openstyle/commit/11d22a3b70f931fa064dcfd267d5122850a0bac5)
- (knip) Register meeting-capture renderer entry loaded via meeting-capture.html by @Maheidem in [6814ae59](https://github.com/Maheidem/openstyle/commit/6814ae59e6c7d82a8f92708d1ed2ed863bcf86eb)

## 1.0.1

### New Features ✨

- (models) Connect to a self-hosted oMLX server for transcription by @Maheidem in [7cf5603c](https://github.com/Maheidem/openstyle/commit/7cf5603c3445884f5697147c2cf5cc6c7a57af70)
- (cleanup) Make the cleanup model's sampling parameters editable by @Maheidem in [70787b97](https://github.com/Maheidem/openstyle/commit/70787b97e8e4b79600cc1d0984ee31d7c66413f4)
- (logging) Write every model request and response to a local `openstyle-trace.log` for troubleshooting — always on, no setting to disable it, and it holds full transcripts and model output (only `Authorization`/`api_key` values are redacted). Never leaves the machine. by @Maheidem in [b60c4cc7](https://github.com/Maheidem/openstyle/commit/b60c4cc7665ea89c090707e3ae82a1c9ba6fa9e9)

### Bug Fixes 🐛

- (create-plugin) Rename the scaffolding CLI from `create-freestyle-plugin` to `create-openstyle-plugin` — the old name is published on npm at 0.0.1/0.0.2, switch to `npx create-openstyle-plugin@latest`. Starter templates now depend on the published `@openstyle/sdk` and the `window.openstyle` bridge instead of a stale `freestyle` reference. by @Maheidem in [a103229b](https://github.com/Maheidem/openstyle/commit/a103229b2f919314bbe89ac2de809c533d08c881), [e0b3aeb1](https://github.com/Maheidem/openstyle/commit/e0b3aeb15504c4dd2fee1bb58afa913d6da9c36c)
- (server) Require auth and an allow-listed origin on the local API; redact credential fields from the bulk settings response by @Maheidem in [198d42d1](https://github.com/Maheidem/openstyle/commit/198d42d1a283b8afdd375238ce8707b3e99e53b7)
- (server) Verify the MLX transcription-worker archive's checksum before extracting and running it by @Maheidem in [198d42d1](https://github.com/Maheidem/openstyle/commit/198d42d1a283b8afdd375238ce8707b3e99e53b7)
- (sdk) Reject non-local import specifiers in the plugin loader, closing a remote-code-execution path. Plugin UI pages now get `window.openstyle` (was `window.freestyle`) and the manifest key is `openstyle` (was `freestyle`, still read as a fallback so installed plugins keep working). by @Maheidem in [198d42d1](https://github.com/Maheidem/openstyle/commit/198d42d1a283b8afdd375238ce8707b3e99e53b7)
- (db) Purge orphaned PostHog/cloud-sync rows left over from old local databases on migration to schema v28 by @Maheidem in [82b9b8f6](https://github.com/Maheidem/openstyle/commit/82b9b8f671abd5267fa5051eae5f0ccf4c8f32b3)
- (electron) Exclude workspace `src`, tsconfigs, and `.turbo` caches from the packaged `app.asar`; clean `dist` before pkgroll builds so stale output can't be packaged by @Maheidem in [8d14b6ed](https://github.com/Maheidem/openstyle/commit/8d14b6edc5f6a13480cd7dd2987e05579ea55796)

### Internal Changes 🔧

- Remove the mobile app from the repo; macOS desktop only going forward (never had a public release — no Android/iOS build ships from `.craft.yml` or the 1.0.0 release assets) by @Maheidem in [198d42d1](https://github.com/Maheidem/openstyle/commit/198d42d1a283b8afdd375238ce8707b3e99e53b7)

### Other

- (plugins) Drop the built-in plugin catalog; plugins are still installable by npm package name, and the Plugins page now shows an empty state instead of a curated list by @Maheidem in [198d42d1](https://github.com/Maheidem/openstyle/commit/198d42d1a283b8afdd375238ce8707b3e99e53b7)
- (server) Rename `FREESTYLE_*` environment variables to `OPENSTYLE_*` (old names still read as a fallback) by @Maheidem in [198d42d1](https://github.com/Maheidem/openstyle/commit/198d42d1a283b8afdd375238ce8707b3e99e53b7)

## 1.0.0

### Bug Fixes 🐛

- (macos) Let ad-hoc signed builds launch — the hardened runtime's library validation was rejecting the app's own ad-hoc signed Electron Framework before any of our code ran by @Maheidem in [ec1c61d8](https://github.com/Maheidem/openstyle/commit/ec1c61d845231e5d3e74e092c8acfe3cdceeee45)
- (server) Fetch the MLX transcription worker from this fork's own releases instead of upstream's, which no longer publishes that asset and 404s by @Maheidem in [0ff929c5](https://github.com/Maheidem/openstyle/commit/0ff929c5634e3e6e9b854d73f8664d4794c16d8c)

### Internal Changes 🔧

- Drop the now-unused better-auth dependency and point the in-app Repository/Report an issue/Contributing links at this fork by @Maheidem in [20f85399](https://github.com/Maheidem/openstyle/commit/20f85399e3505d4007bbb8ea68ebc64d7a01e2cf), [e0911eff](https://github.com/Maheidem/openstyle/commit/e0911eff6a55336be4ad3b9231d9a5c16636b7c4)

### Other

- Fork the project as Openstyle: rename across the product name, bundle id (`com.openstyle.app`), executables, and npm scope (`@freestyle-voice/*` → `@openstyle/*`); new icon set and a rewritten README by @Maheidem in [edc97c85](https://github.com/Maheidem/openstyle/commit/edc97c8540e37577b016dd10d15d2e8c1ddb72d6)
- Remove Freestyle Cloud: the account sign-in gate, billing/subscription/usage UI, cloud STT and cleanup providers, cloud preference sync, and the cloud plugin catalog. On-device transcription (local MLX and whisper.cpp), every bring-your-own-key provider, Remix, vocabulary, shortcuts, per-app tone, and the plugin system are unaffected — the app runs fully local with no account and no mandatory sign-in by @Maheidem in [f1d53be5](https://github.com/Maheidem/openstyle/commit/f1d53be53f9ea15fea28aa19702e474e5b7f9b38), [2a8c252b](https://github.com/Maheidem/openstyle/commit/2a8c252b1ec4e83c7a3565faf02b52a08471cd59)
- Remove PostHog telemetry — no usage data leaves the machine by @Maheidem in [5ce08271](https://github.com/Maheidem/openstyle/commit/5ce08271c2174cf5f8b9e4458200eab3286f5184)

## 0.7.1

### New Features ✨

- Change the electron app log in page copy. by @matteo8p in [#552](https://github.com/freestyle-voice/freestyle/pull/552)

### Bug Fixes 🐛

- Resolve hotkey conflicts by @matteo8p in [#553](https://github.com/freestyle-voice/freestyle/pull/553)

### Internal Changes 🔧

#### Server

- Take model-cost lookup off the transcription response path by @MathurAditya724 in [#551](https://github.com/freestyle-voice/freestyle/pull/551)
- Cache prepared statements, batch settings reads, index hot-path tables by @MathurAditya724 in [#549](https://github.com/freestyle-voice/freestyle/pull/549)

#### Other

- (electron) Bound the plugin WebContentsView cache with an LRU cap by @MathurAditya724 in [#550](https://github.com/freestyle-voice/freestyle/pull/550)

## 0.7.0

### New Features ✨

- (desktop) Show INR pricing for India via cloud geo endpoint by @MathurAditya724 in [#536](https://github.com/freestyle-voice/freestyle/pull/536)
- (mobile) History stats, privacy controls, translate, help, sound feedback by @MathurAditya724 in [#539](https://github.com/freestyle-voice/freestyle/pull/539)
- (pill) Give the voice pill an arrival and some better endings by @tigerisaac in [#541](https://github.com/freestyle-voice/freestyle/pull/541)
- Remix prototype by @matteo8p in [#534](https://github.com/freestyle-voice/freestyle/pull/534)
- Add local dismissible notifications store and useDismissible hook by @MathurAditya724 in [#538](https://github.com/freestyle-voice/freestyle/pull/538)
- Show the update banner everywhere by @matteo8p in [#531](https://github.com/freestyle-voice/freestyle/pull/531)
- Cloud sync of cleanup preferences + profile fields (cloud-canonical) by @MathurAditya724 in [#520](https://github.com/freestyle-voice/freestyle/pull/520)
- Handle Soniox max pending chunks by @matteo8p in [#532](https://github.com/freestyle-voice/freestyle/pull/532)
- Modify readme and project roadmap by @matteo8p in [#529](https://github.com/freestyle-voice/freestyle/pull/529)
- New readme to adjust the identity of the project. by @matteo8p in [#528](https://github.com/freestyle-voice/freestyle/pull/528)

### Bug Fixes 🐛

#### Pill

- Remove per-recording settings fetch and anchor pill to focused display by @MathurAditya724 in [#547](https://github.com/freestyle-voice/freestyle/pull/547)
- Better handling of short transcriptions by @tigerisaac in [#540](https://github.com/freestyle-voice/freestyle/pull/540)

#### Remix

- Stop advertising web_search on the BYOK path by @MathurAditya724 in [#546](https://github.com/freestyle-voice/freestyle/pull/546)
- BeUI polishing and strip movement fix by @tigerisaac in [#544](https://github.com/freestyle-voice/freestyle/pull/544)

#### Other

- (electron) Default Windows push-to-talk hotkey to Right Alt by @andstonk in [#527](https://github.com/freestyle-voice/freestyle/pull/527)
- (mobile) Auto-scroll keyboard live transcript instead of truncating by @MathurAditya724 in [#533](https://github.com/freestyle-voice/freestyle/pull/533)
- When the user is logged out, show the log in page so they can log back in by @matteo8p in [#530](https://github.com/freestyle-voice/freestyle/pull/530)

### Documentation 📚

- (remix) Restore beUI vendoring notes and flag provider deps by @MathurAditya724 in [#545](https://github.com/freestyle-voice/freestyle/pull/545)

### Internal Changes 🔧

- (changelog) Skip preview for external fork PRs by @MathurAditya724 in [389058fd](https://github.com/freestyle-voice/freestyle/commit/389058fd1fd0796b91f924d99e6c2c37a7208a37)
- (electron) Stop flaky macOS permission E2E from red-lining CI by @MathurAditya724 in [#537](https://github.com/freestyle-voice/freestyle/pull/537)
- Stop resending cloud-synced cleanup prefs to Freestyle Cloud by @MathurAditya724 in [#535](https://github.com/freestyle-voice/freestyle/pull/535)

## 0.6.2

### New Features ✨

- (mobile) Live voice-keyboard setup detection by @MathurAditya724 in [#518](https://github.com/freestyle-voice/freestyle/pull/518)
- Create the ability to translate on the fly by @matteo8p in [#523](https://github.com/freestyle-voice/freestyle/pull/523)
- More robust language enforcement by @matteo8p in [#522](https://github.com/freestyle-voice/freestyle/pull/522)
- In-app profile editing (name + connected accounts) by @MathurAditya724 in [#515](https://github.com/freestyle-voice/freestyle/pull/515)
- Locale-aware number formatting for usage stats by @MathurAditya724 in [#513](https://github.com/freestyle-voice/freestyle/pull/513)
- Voice pill redesign by @tigerisaac in [#509](https://github.com/freestyle-voice/freestyle/pull/509)
- Refine sidebar profile tile and add profile shortcut by @MathurAditya724 in [#514](https://github.com/freestyle-voice/freestyle/pull/514)

### Bug Fixes 🐛

- (electron) Improve permission handling for dictation startup by @GatikTulsiani07 in [#516](https://github.com/freestyle-voice/freestyle/pull/516)
- Fix a widget position going to custom whenever you are switching to a different monitor by @matteo8p in [#521](https://github.com/freestyle-voice/freestyle/pull/521)
- Preserve right-side modifier-only hotkeys (RightCommand etc.) by @symphonix84 in [#449](https://github.com/freestyle-voice/freestyle/pull/449)

## 0.6.1

### New Features ✨

- (Biasing) Get Soniox ASR biasing to work properly. by @matteo8p in [#504](https://github.com/freestyle-voice/freestyle/pull/504)
- (cleanup) Fetch cleanup-prompt config from Freestyle Cloud with offline fallback by @MathurAditya724 in [#502](https://github.com/freestyle-voice/freestyle/pull/502)
- (mobile) Resident keyboard dictation session by @MathurAditya724 in [#492](https://github.com/freestyle-voice/freestyle/pull/492)
- (models) Add OpenRouter AI gateway for cleanup post-processing by @MathurAditya724 in [#501](https://github.com/freestyle-voice/freestyle/pull/501)
- New sidebar stats experience and rename from dictionary to shortcuts by @matteo8p in [#505](https://github.com/freestyle-voice/freestyle/pull/505)

### Bug Fixes 🐛

- Fix diff mode on the electron app by @matteo8p in [#503](https://github.com/freestyle-voice/freestyle/pull/503)

## 0.6.0

### New Features ✨

#### Billing

- Add denominator to billing by @matteo8p in [#493](https://github.com/freestyle-voice/freestyle/pull/493)
- Add billing to freestyle by @matteo8p in [#484](https://github.com/freestyle-voice/freestyle/pull/484)

#### Mobile

- Add Sign in with Apple button by @MathurAditya724 in [#491](https://github.com/freestyle-voice/freestyle/pull/491)
- Integrate Sentry for error tracking and session replay by @MathurAditya724 in [#488](https://github.com/freestyle-voice/freestyle/pull/488)
- Configure EAS Submit for App Store & Play Store by @MathurAditya724 in [#487](https://github.com/freestyle-voice/freestyle/pull/487)
- Expo app with iOS voice keyboard extension by @MathurAditya724 in [#482](https://github.com/freestyle-voice/freestyle/pull/482)

#### Plugins

- Give Freestyle Cloud users an LLM capability by @MathurAditya724 in [#476](https://github.com/freestyle-voice/freestyle/pull/476)
- Forward beforeCleanup system fragments to Freestyle Cloud by @MathurAditya724 in [#474](https://github.com/freestyle-voice/freestyle/pull/474)
- Overhaul plugin pipeline with cancellation, capture hooks, and LLM capability by @MathurAditya724 in [#462](https://github.com/freestyle-voice/freestyle/pull/462)

#### Other

- (analytics) Track app context and tone destination in PostHog by @MathurAditya724 in [#472](https://github.com/freestyle-voice/freestyle/pull/472)
- (models) Support custom OpenAI-compatible STT endpoints by @MathurAditya724 in [#479](https://github.com/freestyle-voice/freestyle/pull/479)
- (settings) Connect to a self-hosted server from the Network tab by @MathurAditya724 in [#475](https://github.com/freestyle-voice/freestyle/pull/475)
- Make streaming audio always-on by @MathurAditya724 in [#494](https://github.com/freestyle-voice/freestyle/pull/494)

### Bug Fixes 🐛

#### Mobile

- Declare keyboard extension for EAS credential provisioning by @MathurAditya724 in [1752f317](https://github.com/freestyle-voice/freestyle/commit/1752f3174cb5ea26ccacb78d434cf94383671d28)
- Harden resource-bundle signing plugin by @MathurAditya724 in [197f8216](https://github.com/freestyle-voice/freestyle/commit/197f8216c8bfd5ea709e8e3de111f9ab18b5c8e2)
- EAS iOS build credentials + resource-bundle signing by @MathurAditya724 in [07897a9f](https://github.com/freestyle-voice/freestyle/commit/07897a9fef3886609f641a0aa1405fd050719c3c)

#### Other

- (server) Keep Freestyle Cloud session alive before 7-day token expiry by @MathurAditya724 in [#490](https://github.com/freestyle-voice/freestyle/pull/490)
- (shell) Remove "Star the repo" text from GitHub icon by @MathurAditya724 in [#471](https://github.com/freestyle-voice/freestyle/pull/471)

### Documentation 📚

- Refresh plugin system for the new pipeline API by @MathurAditya724 in [#478](https://github.com/freestyle-voice/freestyle/pull/478)

### Internal Changes 🔧

- (mobile) Set app version to 0.0.1 by @MathurAditya724 in [c388c81f](https://github.com/freestyle-voice/freestyle/commit/c388c81fb04e931dd69e450aa5a15bcaf6790ad2)
- (models) Drive endpoint connect forms with react-hook-form by @MathurAditya724 in [#480](https://github.com/freestyle-voice/freestyle/pull/480)
- Cleanup by @MathurAditya724 in [#495](https://github.com/freestyle-voice/freestyle/pull/495)
- Cache native binary compilation with turbo by @MathurAditya724 in [#486](https://github.com/freestyle-voice/freestyle/pull/486)

### Other

- Create eas.json by @MathurAditya724 in [b330aec8](https://github.com/freestyle-voice/freestyle/commit/b330aec867e075f27c96ee086a18f65616810adf)

## 0.5.2

### New Features ✨

- Restore streaming audio behind experimental flag by @MathurAditya724 in [#467](https://github.com/freestyle-voice/freestyle/pull/467)

### Bug Fixes 🐛

- (plugins) Replace plain text loading state with skeleton animations by @MathurAditya724 in [#469](https://github.com/freestyle-voice/freestyle/pull/469)
- (settings) Invalidate history queries after clearing data by @MathurAditya724 in [#468](https://github.com/freestyle-voice/freestyle/pull/468)

## 0.5.1

### New Features ✨

#### Plugins

- Fetch catalog from cloud with static fallback by @MathurAditya724 in [#464](https://github.com/freestyle-voice/freestyle/pull/464)
- Show plugin UI pages as sidebar nav items by @MathurAditya724 in [#463](https://github.com/freestyle-voice/freestyle/pull/463)

#### Other

- (server) Deepgram AI SDK provider + Freestyle Cloud connection prewarm by @MathurAditya724 in [#460](https://github.com/freestyle-voice/freestyle/pull/460)
- Extract shared @freestyle-voice/stt package and migrate apps/server by @MathurAditya724 in [#446](https://github.com/freestyle-voice/freestyle/pull/446)

### Bug Fixes 🐛

- (settings) Reorder pill position options top-first by @MathurAditya724 in [#454](https://github.com/freestyle-voice/freestyle/pull/454)
- Update cloud plugins endpoint URL by @MathurAditya724 in [#465](https://github.com/freestyle-voice/freestyle/pull/465)
- MacOS Fn/paste hotkey desync and local server error logging by @MathurAditya724 in [#457](https://github.com/freestyle-voice/freestyle/pull/457)

### Internal Changes 🔧

#### Electron

- Defer AI SDK loading and non-critical boot work by @MathurAditya724 in [#453](https://github.com/freestyle-voice/freestyle/pull/453)
- Add bundle analysis and lazy-load i18n locales by @MathurAditya724 in [#451](https://github.com/freestyle-voice/freestyle/pull/451)

#### Server

- Unify cloud model adapters behind provider registries by @MathurAditya724 in [#459](https://github.com/freestyle-voice/freestyle/pull/459)
- Lazy-load local ASR servers with on-demand pre-warm by @MathurAditya724 in [#456](https://github.com/freestyle-voice/freestyle/pull/456)

#### Other

- (cloud-usage) Manual refresh instead of per-transcription refetch by @MathurAditya724 in [#458](https://github.com/freestyle-voice/freestyle/pull/458)
- Enforce conventional commit PR titles by @MathurAditya724 in [#450](https://github.com/freestyle-voice/freestyle/pull/450)

## 0.5.0

### New Features ✨

- Auto-delete transcription history after a configurable period by @dchaudhari7177 in [#424](https://github.com/freestyle-voice/freestyle/pull/424)

### Other

- Add trailing white space to paste. by @matteo8p in [#445](https://github.com/freestyle-voice/freestyle/pull/445)

## 0.4.5

### Bug Fixes 🐛

- (history) Disable reset on defaults and clear filter panel bg by @MathurAditya724 in [#440](https://github.com/freestyle-voice/freestyle/pull/440)
- (models) Remove non-interactive On-device row from API keys section by @MathurAditya724 in [#442](https://github.com/freestyle-voice/freestyle/pull/442)

### Other

- release: 0.1.1 by @MathurAditya724 in [4957a23c](https://github.com/freestyle-voice/freestyle/commit/4957a23cc7a230ae3dd1d67bf7aa152a87930e79)
- release: 0.4.4 by @MathurAditya724 in [0c2a364e](https://github.com/freestyle-voice/freestyle/commit/0c2a364ef8aba21c3d8b37fe2f37cccac35f7313)

## 0.4.4

### New Features ✨

- (history) Persist filters and add global view toggles by @MathurAditya724 in [#435](https://github.com/freestyle-voice/freestyle/pull/435)
- Diff mode for AI-edited history entries by @dchaudhari7177 in [#425](https://github.com/freestyle-voice/freestyle/pull/425)
- Send custom vocabulary to cloud v2 transcribe by @MathurAditya724 in [#428](https://github.com/freestyle-voice/freestyle/pull/428)
- Add "Always on" option to MLX model warming (never unload) by @Maheidem in [#407](https://github.com/freestyle-voice/freestyle/pull/407)

### Bug Fixes 🐛

- (ui) Match filter button height with searchbar in history page by @dchaudhari7177 in [#423](https://github.com/freestyle-voice/freestyle/pull/423)

### Other

- Harden API validation and tighten renderer performance by @MathurAditya724 in [#436](https://github.com/freestyle-voice/freestyle/pull/436)
- Replace history filter drawer with the inline filter panel by @tulsianigatik07-tech in [#426](https://github.com/freestyle-voice/freestyle/pull/426)
- Add softer tone sound by @matteo8p in [#433](https://github.com/freestyle-voice/freestyle/pull/433)
- Fix/model page rework by @tigerisaac in [#431](https://github.com/freestyle-voice/freestyle/pull/431)
- Remove asr biasing from the settings page. Modify the onboarding page by @matteo8p in [#432](https://github.com/freestyle-voice/freestyle/pull/432)
- Change sidebar color and the scrolling of the right card by @matteo8p in [#430](https://github.com/freestyle-voice/freestyle/pull/430)
- Shortened roadmap by @matteo8p in [#429](https://github.com/freestyle-voice/freestyle/pull/429)
- Remove extra bottom spacing on the settings page by @tulsianigatik07-tech in [#422](https://github.com/freestyle-voice/freestyle/pull/422)
- Restore independent Freestyle Cloud transcription and cleanup by @MathurAditya724 in [#427](https://github.com/freestyle-voice/freestyle/pull/427)
- Enable Tone panel and switch cloud transcribe to v2 by @MathurAditya724 in [#416](https://github.com/freestyle-voice/freestyle/pull/416)
- Users of an old Qwen3-ASR version must update to the newest one upon use. by @matteo8p in [#414](https://github.com/freestyle-voice/freestyle/pull/414)

## 0.4.3

### Bug Fixes 🐛

- (electron) Normalize transcription pill bars to the voice band by @AyushSrivastava1818 in [#376](https://github.com/freestyle-voice/freestyle/pull/376)
- Pin transformers to <5.13 in mlx-asr worker build by @Maheidem in [#404](https://github.com/freestyle-voice/freestyle/pull/404)

### Other

- Remove MCP endpoint by @matteo8p in [#412](https://github.com/freestyle-voice/freestyle/pull/412)
- Simplify the transcription logic on the front end (v3) by @matteo8p in [#411](https://github.com/freestyle-voice/freestyle/pull/411)
- Remove streaming capacity by @matteo8p in [#410](https://github.com/freestyle-voice/freestyle/pull/410)
- NORMALIZE UI LABEL TYPOGRAPHY by @tulsianigatik07-tech in [#409](https://github.com/freestyle-voice/freestyle/pull/409)
- Feat/tone page rework by @tigerisaac in [#408](https://github.com/freestyle-voice/freestyle/pull/408)
- Add directories to tsconfig. by @matteo8p in [#406](https://github.com/freestyle-voice/freestyle/pull/406)

## 0.4.2

### Bug Fixes 🐛

- (stt) Send vocabulary bias to Freestyle Cloud streaming by @tigerisaac in [#398](https://github.com/freestyle-voice/freestyle/pull/398)
- Compound hotkey suppression blocks dictation activation by @MathurAditya724 in [#396](https://github.com/freestyle-voice/freestyle/pull/396)

### Internal Changes 🔧

- (onboarding) Use provider-neutral sign-in icon and primary button by @MathurAditya724 in [#395](https://github.com/freestyle-voice/freestyle/pull/395)

### Other

- Fix High/Med cleanup prompts to be more consistent by @tigerisaac in [#397](https://github.com/freestyle-voice/freestyle/pull/397)

## 0.4.1

### Bug Fixes 🐛

- (server) Retry stale-socket resets on Freestyle Cloud calls by @MathurAditya724 in [#392](https://github.com/freestyle-voice/freestyle/pull/392)
- Handle rejected initial update check to avoid false crash reports by @MathurAditya724 in [#393](https://github.com/freestyle-voice/freestyle/pull/393)

## 0.4.0

### New Features ✨

- (server) Migrate cloud transcription to v2 (batch + streaming) by @MathurAditya724 in [#387](https://github.com/freestyle-voice/freestyle/pull/387)
- Enterprise proxy and custom CA support for model downloads by @MathurAditya724 in [#388](https://github.com/freestyle-voice/freestyle/pull/388)

### Bug Fixes 🐛

- (ci) Keep package releases out of GitHub "Latest" so app auto-update works by @MathurAditya724 in [#381](https://github.com/freestyle-voice/freestyle/pull/381)
- Consolidate two LLM settings queries into one (#255) by @Olaiwonismail in [#389](https://github.com/freestyle-voice/freestyle/pull/389)

### Documentation 📚

- Document voice-commands plugin and new SDK capabilities by @MathurAditya724 in [c4bb3e32](https://github.com/freestyle-voice/freestyle/commit/c4bb3e32738412d04204f41f1d837e515e13c451)

### Internal Changes 🔧

- (server) Tighten local LLM settings types and reuse timeout constant by @MathurAditya724 in [#390](https://github.com/freestyle-voice/freestyle/pull/390)

### Other

- Phase 2 of some stability cleanups by @matteo8p in [#386](https://github.com/freestyle-voice/freestyle/pull/386)
- Phase 1 prs for stability improvements by @matteo8p in [#384](https://github.com/freestyle-voice/freestyle/pull/384)
- Include app stability specs by @matteo8p in [#383](https://github.com/freestyle-voice/freestyle/pull/383)

## 0.3.4

### New Features ✨

- Add docs site to monorepo at apps/docs by @MathurAditya724 in [#374](https://github.com/freestyle-voice/freestyle/pull/374)

### Bug Fixes 🐛

- (electron) Improve light mode macOS glass readability by @siddharthkul in [#378](https://github.com/freestyle-voice/freestyle/pull/378)
- Support pnpm 11 electron installs by @tigerisaac in [#377](https://github.com/freestyle-voice/freestyle/pull/377)

### Documentation 📚

- Add Features section and plugin dev link workflow by @MathurAditya724 in [#375](https://github.com/freestyle-voice/freestyle/pull/375)

## 0.3.3

### New Features ✨

- Add plugin update system with version checking and one-click updates by @MathurAditya724 in [#355](https://github.com/freestyle-voice/freestyle/pull/355)

## 0.3.2

### Bug Fixes 🐛

- (ui) Use popper positioning for select dropdowns by @MathurAditya724 in [#343](https://github.com/freestyle-voice/freestyle/pull/343)
- Show voice pill on the monitor under the cursor by @MathurAditya724 in [#349](https://github.com/freestyle-voice/freestyle/pull/349)
- Collapse spurious line breaks from local ASR transcripts by @MathurAditya724 in [#348](https://github.com/freestyle-voice/freestyle/pull/348)
- Make plugin protocol/IPC registration and DB init idempotent by @MathurAditya724 in [#347](https://github.com/freestyle-voice/freestyle/pull/347)
- Correct macos hotkey suppression matching by @tigerisaac in [#346](https://github.com/freestyle-voice/freestyle/pull/346)
- Keep source language during cleanup in auto-detect mode by @MathurAditya724 in [#345](https://github.com/freestyle-voice/freestyle/pull/345)
- Stop whisper server before deleting model file by @MathurAditya724 in [#344](https://github.com/freestyle-voice/freestyle/pull/344)

### Other

- [Clean up] Remove custom server URLs from settings by @matteo8p in [#342](https://github.com/freestyle-voice/freestyle/pull/342)
- package back to 0.0.0 by @matteo8p in [#339](https://github.com/freestyle-voice/freestyle/pull/339)
- [Plugin] Profanity filter plugin by @matteo8p in [#338](https://github.com/freestyle-voice/freestyle/pull/338)

## 0.3.1

### New Features ✨

- Add cloud usage display to sidebar and today page by @MathurAditya724 in [#335](https://github.com/freestyle-voice/freestyle/pull/335)

### Bug Fixes 🐛

- Provider logo visibility on selected filter pill and reduce pill left padding by @MathurAditya724 in [ed970d4a](https://github.com/freestyle-voice/freestyle/commit/ed970d4a1eb2f7a2491dd741b70eff3de35bc7af)

## 0.3.0

### New Features ✨

- Add plugin middleware support with built-in auth and cloud-sync plugins by @MathurAditya724 in [#329](https://github.com/freestyle-voice/freestyle/pull/329)
- Sync cleanup preferences to Freestyle Cloud by @MathurAditya724 in [#328](https://github.com/freestyle-voice/freestyle/pull/328)

### Other

- [Fix] Register all privileged schemes in one call by @matteo8p in [#331](https://github.com/freestyle-voice/freestyle/pull/331)
- Ignore npm format warnings by @matteo8p in [#330](https://github.com/freestyle-voice/freestyle/pull/330)

## 0.2.1

### New Features ✨

- Configurable post-processing intensity (Low/Medium/High/Custom) by @MathurAditya724 in [#301](https://github.com/freestyle-voice/freestyle/pull/301)
- Run the server standalone (Docker) and connect the app to it by @MathurAditya724 in [#297](https://github.com/freestyle-voice/freestyle/pull/297)

### Bug Fixes 🐛

- Minor changes in server routes by @MathurAditya724 in [2ef92aa2](https://github.com/freestyle-voice/freestyle/commit/2ef92aa281f225882b566b07327b458072a9cf94)

### Internal Changes 🔧

- (ui) Unify on shadcn components by @MathurAditya724 in [#298](https://github.com/freestyle-voice/freestyle/pull/298)

### Other

- Clearer Settings page by @tigerisaac in [#288](https://github.com/freestyle-voice/freestyle/pull/288)
- Fix Linux whisper-server AVX-512 crash by @andrewjsalzer in [#296](https://github.com/freestyle-voice/freestyle/pull/296)
- Add Groq Whisper Large v3 to the voice model catalog. by @tigerisaac in [#299](https://github.com/freestyle-voice/freestyle/pull/299)

## 0.2.0

### New Features ✨

- Volume pausing and/or ducking on recording by @MaxBtrn in [#226](https://github.com/freestyle-voice/freestyle/pull/226)

### Bug Fixes 🐛

#### Linux

- Use persistent uinput helper for Wayland paste by @xikhar in [#268](https://github.com/freestyle-voice/freestyle/pull/268)
- Show app icon in GNOME launcher and dock by @andrewjsalzer in [#246](https://github.com/freestyle-voice/freestyle/pull/246)

#### Other

- Move toLowerCase() outside loop in formats match endpoint by @kev0-4 in [#267](https://github.com/freestyle-voice/freestyle/pull/267)
- Detect terminal focus for Linux paste on Wayland by @andrewjsalzer in [#218](https://github.com/freestyle-voice/freestyle/pull/218)

### Internal Changes 🔧

- Centralize settings key in a single file by @MaxBtrn in [#278](https://github.com/freestyle-voice/freestyle/pull/278)
- Add vocabulary-bias unit tests and vocabulary API coverage by @anish808 in [#228](https://github.com/freestyle-voice/freestyle/pull/228)

### Other

- Fix onboarding flow and add the help page. by @matteo8p in [#286](https://github.com/freestyle-voice/freestyle/pull/286)
- pnpm format by @matteo8p in [#285](https://github.com/freestyle-voice/freestyle/pull/285)
- format' by @matteo8p in [fd977874](https://github.com/freestyle-voice/freestyle/commit/fd977874fa0490899b991e9a5c00872cdaa2d308)
- Qwen Partial Streaming removal by @tigerisaac in [#260](https://github.com/freestyle-voice/freestyle/pull/260)
- Fix pnpm format by @matteo8p in [#284](https://github.com/freestyle-voice/freestyle/pull/284)
- Enhance: Added new languages for i18n localization by @srirae in [#244](https://github.com/freestyle-voice/freestyle/pull/244)
- New buttons and formatting by @matteo8p in [#265](https://github.com/freestyle-voice/freestyle/pull/265)
- Add Soniox realtime STT with upgraded LLM processing pipeline by @tigerisaac in [#240](https://github.com/freestyle-voice/freestyle/pull/240)
- Fix toggle-mode hotkey spam pill UI bugs by @andrewjsalzer in [#248](https://github.com/freestyle-voice/freestyle/pull/248)
- More robust language handling by @matteo8p in [#250](https://github.com/freestyle-voice/freestyle/pull/250)
- Add SenseVoice Small as a Local MLX ASR model by @LauraGPT in [#236](https://github.com/freestyle-voice/freestyle/pull/236)
- readme by @matteo8p in [#241](https://github.com/freestyle-voice/freestyle/pull/241)
- content machine by @matteo8p in [c56396fb](https://github.com/freestyle-voice/freestyle/commit/c56396fbe719851e5c500228fdebe710ada64cb7)

## 0.1.8

### Bug Fixes 🐛

- Restore hotkey after ESC cancels dictation (#232) by @anish808 in [#233](https://github.com/freestyle-voice/freestyle/pull/233)
- Use platform-appropriate device copy on Linux and Windows by @andrewjsalzer in [#217](https://github.com/freestyle-voice/freestyle/pull/217)

### Other

- Update platform default push-to-talk hotkeys by @tigerisaac in [#230](https://github.com/freestyle-voice/freestyle/pull/230)
- Cross platform stability fixes by @matteo8p in [#227](https://github.com/freestyle-voice/freestyle/pull/227)
- cross platform audit by @matteo8p in [#225](https://github.com/freestyle-voice/freestyle/pull/225)
- onboarding funnel by @matteo8p in [f9fc6912](https://github.com/freestyle-voice/freestyle/commit/f9fc6912d31cf9c26318ea5ca4135d6012ff545a)
- Implement opiniated method to choosing models. by @matteo8p in [#224](https://github.com/freestyle-voice/freestyle/pull/224)
- Transcription optimize 2 by @matteo8p in [#223](https://github.com/freestyle-voice/freestyle/pull/223)
- Optimize transcribe first pass by @matteo8p in [#222](https://github.com/freestyle-voice/freestyle/pull/222)
- Transcribe stability improvements by @matteo8p in [#221](https://github.com/freestyle-voice/freestyle/pull/221)
- Feat/history filter panel by @shawnriju in [#211](https://github.com/freestyle-voice/freestyle/pull/211)
- Refactor React components by @matteo8p in [#199](https://github.com/freestyle-voice/freestyle/pull/199)

## 0.1.7

### Bug Fixes 🐛

- Prevent multiple instances on Linux and persist autostart setting by @MathurAditya724 in [#210](https://github.com/freestyle-voice/freestyle/pull/210)
- Pill not showing on macOS and consecutive MLX transcription failures by @MathurAditya724 in [#209](https://github.com/freestyle-voice/freestyle/pull/209)
- Percent-encode x-app-context header to avoid fetch failure on non-Latin1 window titles by @vbp1 in [#208](https://github.com/freestyle-voice/freestyle/pull/208)
- Allow deleting inactive cleanup providers by @shikhargen in [#200](https://github.com/freestyle-voice/freestyle/pull/200)
- Improve paste handling on Linux for Wayland and X11 by @shikhargen in [#196](https://github.com/freestyle-voice/freestyle/pull/196)

### Internal Changes 🔧

- Add opencode agent skills for frontend, React, and shadcn by @MathurAditya724 in [#207](https://github.com/freestyle-voice/freestyle/pull/207)
- Remove subtitle from Vocabulary page header by @Agastya18 in [#197](https://github.com/freestyle-voice/freestyle/pull/197)

### Other

- replace raw fetch calls with typed getClient() RPC by @MathurAditya724 in [d00025d7](https://github.com/freestyle-voice/freestyle/commit/d00025d77b3a5a32ddd85824ed7c79e781a9e8a0)
- increase models.dev cache TTL from 10 min to 6 hours by @MathurAditya724 in [da42677f](https://github.com/freestyle-voice/freestyle/commit/da42677f543baaa9869bf3e26f2a15e9eeed6619)
- Delete package-lock.json by @MathurAditya724 in [8c9ee02f](https://github.com/freestyle-voice/freestyle/commit/8c9ee02f0b2167eac11c0b96a5f8c5f2451085a9)
- Completely refactor the models page. by @matteo8p in [#206](https://github.com/freestyle-voice/freestyle/pull/206)
- Refactor React components by @matteo8p in [#199](https://github.com/freestyle-voice/freestyle/pull/199)

## 0.1.6

### Bug Fixes 🐛

- Kill whisper-server and other child processes on app quit by @MathurAditya724 in [#193](https://github.com/freestyle-voice/freestyle/pull/193)
- Remove subtext on the models page by @MFA-G in [#185](https://github.com/freestyle-voice/freestyle/pull/185)
- Remove subtext on the settings page by @EvolutionX-10 in [#186](https://github.com/freestyle-voice/freestyle/pull/186)
- Navigate to settings page when clicking update notifications by @MathurAditya724 in [#177](https://github.com/freestyle-voice/freestyle/pull/177)

### Other

- Use `@huggingface/hub` to download MLX models by @matteo8p in [#190](https://github.com/freestyle-voice/freestyle/pull/190)
- Use Huggingface Hub for model downloads by @matteo8p in [#189](https://github.com/freestyle-voice/freestyle/pull/189)

## 0.1.5

- Electron paste issue by @matteo8p in [#175](https://github.com/freestyle-voice/freestyle/pull/175)

## 0.1.4

### New Features ✨

- Auto-update managed mlx worker by @tigerisaac in [#169](https://github.com/freestyle-voice/freestyle/pull/169)
- Add real progress tracking for MLX model weight downloads by @MathurAditya724 in [#161](https://github.com/freestyle-voice/freestyle/pull/161)

### Bug Fixes 🐛

- (ui) Models page polish by @shawnriju in [#163](https://github.com/freestyle-voice/freestyle/pull/163)
- Polish pill panning — drag cursor, bounds checking, custom position lifecycle by @MathurAditya724 in [#171](https://github.com/freestyle-voice/freestyle/pull/171)
- Gate tray setContextMenu to Linux only to preserve macOS click behavior by @MathurAditya724 in [#172](https://github.com/freestyle-voice/freestyle/pull/172)
- Linux issues - program can't be closed, processes still hanging by @kajalkattige30 in [#162](https://github.com/freestyle-voice/freestyle/pull/162)
- Wait for native key listener READY before confirming hotkey registration by @MathurAditya724 in [#167](https://github.com/freestyle-voice/freestyle/pull/167)

### Other

- Enhance 111: Adding panning to pill widget by @srirae in [#164](https://github.com/freestyle-voice/freestyle/pull/164)
- Fix hog transcribe capture by @matteo8p in [#170](https://github.com/freestyle-voice/freestyle/pull/170)
- Modify our onboarding flow. by @matteo8p in [#166](https://github.com/freestyle-voice/freestyle/pull/166)

## 0.1.3

### New Features ✨

- Validate API keys on save with per-provider health checks by @MathurAditya724 in [#159](https://github.com/freestyle-voice/freestyle/pull/159)

### Bug Fixes 🐛

- (macos) Use modern System Settings URL for microphone privacy pane by @MathurAditya724 in [#151](https://github.com/freestyle-voice/freestyle/pull/151)
- Update download button not triggering download or showing progress by @MathurAditya724 in [#157](https://github.com/freestyle-voice/freestyle/pull/157)
- Register Escape cancel shortcut on all platforms, not just Windows by @MathurAditya724 in [#155](https://github.com/freestyle-voice/freestyle/pull/155)
- Prevent MLX ASR worker unload while transcriptions are in flight by @MathurAditya724 in [#154](https://github.com/freestyle-voice/freestyle/pull/154)
- Add structured Winston logger and fix EPIPE crash on Linux AppImage by @MathurAditya724 in [#153](https://github.com/freestyle-voice/freestyle/pull/153)
- Remove onboarding skip, stop repeated update notifications, dynamic menu labels by @MathurAditya724 in [#150](https://github.com/freestyle-voice/freestyle/pull/150)

### Other

- Implement "Hard Reset" that completely resets Freestyle (Dev only) by @matteo8p in [#152](https://github.com/freestyle-voice/freestyle/pull/152)
- Fix transcription language in streaming path + macOS Accessibility prompt/URL by @BransTiong in [#149](https://github.com/freestyle-voice/freestyle/pull/149)

## 0.1.2

### New Features ✨

- Add output mode setting to copy instead of paste by @Olaiwonismail in [#141](https://github.com/freestyle-voice/freestyle/pull/141)

### Bug Fixes 🐛

- Address MLX streaming parallel-load follow-ups by @MathurAditya724 in [#146](https://github.com/freestyle-voice/freestyle/pull/146)

### Other

- MLX Streaming + Parallel loading by @tigerisaac in [#143](https://github.com/freestyle-voice/freestyle/pull/143)
- Add CI Status summary job to satisfy ruleset required check by @MathurAditya724 in [#145](https://github.com/freestyle-voice/freestyle/pull/145)

## 0.1.1

### Internal Changes 🔧

- Faster dashboard init and local fonts for both windows by @MathurAditya724 in [#134](https://github.com/freestyle-voice/freestyle/pull/134)
- Reduce pill initialization time on hotkey press by @MathurAditya724 in [#133](https://github.com/freestyle-voice/freestyle/pull/133)

### Other

- Fix hotkey binding by @tigerisaac in [#131](https://github.com/freestyle-voice/freestyle/pull/131)

## 0.1.0

### Bug Fixes 🐛

- Guard deferred startup tasks against missing FREESTYLE_DB_PATH by @MathurAditya724 in [#127](https://github.com/freestyle-voice/freestyle/pull/127)
- Cmake ENOENT on macOS when launched from Finder due to missing Homebrew PATH by @MathurAditya724 in [#125](https://github.com/freestyle-voice/freestyle/pull/125)
- Local Whisper model fails to start on Windows due to binary path mismatch by @MathurAditya724 in [#124](https://github.com/freestyle-voice/freestyle/pull/124)

### Internal Changes 🔧

- Parallelize mic acquisition and app context fetch to reduce pill initialization delay by @MathurAditya724 in [#121](https://github.com/freestyle-voice/freestyle/pull/121)

## 0.0.13

### Bug Fixes 🐛

- MLX onboarding selection bugs and local provider UI by @MathurAditya724 in [#116](https://github.com/freestyle-voice/freestyle/pull/116)
- Address review findings from vocabulary and streaming PRs by @MathurAditya724 in [#114](https://github.com/freestyle-voice/freestyle/pull/114)

### Internal Changes 🔧

- Add E2E tests for API server and Electron app by @MathurAditya724 in [#113](https://github.com/freestyle-voice/freestyle/pull/113)

### Other

- Add basic telemetry by @matteo8p in [#117](https://github.com/freestyle-voice/freestyle/pull/117)
- Freestyle desktop app UI opens by default all the time by @matteo8p in [#115](https://github.com/freestyle-voice/freestyle/pull/115)
- MLX local models with Qwen3 by @tigerisaac in [#112](https://github.com/freestyle-voice/freestyle/pull/112)
- ASR Vocabulary biasing and Streaming fixes by @tigerisaac in [#82](https://github.com/freestyle-voice/freestyle/pull/82)

## 0.0.12

### Bug Fixes 🐛

- Add Apple Events entitlement to fix paste on macOS by @MathurAditya724 in [#108](https://github.com/freestyle-voice/freestyle/pull/108)

## 0.0.11

### New Features ✨

- Add launch at startup setting and fix accessibility permission check by @MathurAditya724 in [#106](https://github.com/freestyle-voice/freestyle/pull/106)

### Other

- MIT license by @matteo8p in [#103](https://github.com/freestyle-voice/freestyle/pull/103)
- fixed Issue: 73 by @srirae in [#102](https://github.com/freestyle-voice/freestyle/pull/102)

## 0.0.10

### Bug Fixes 🐛

- Set app name to Freestyle in macOS menu bar by @MathurAditya724 in [#100](https://github.com/freestyle-voice/freestyle/pull/100)

### Other

- Changed settings window size by @kaito-undefined in [#93](https://github.com/freestyle-voice/freestyle/pull/93)

## 0.0.9

### New Features ✨

- Unify model picker cards by @shikhargen in [#96](https://github.com/freestyle-voice/freestyle/pull/96)

### Bug Fixes 🐛

- Update & restart button and download state tracking by @MathurAditya724 in [#98](https://github.com/freestyle-voice/freestyle/pull/98)
- Remove feedback feature (#52) by @Olaiwonismail in [#74](https://github.com/freestyle-voice/freestyle/pull/74)

## 0.0.8

### New Features ✨

- Implement full onboarding flow by @MathurAditya724 in [#87](https://github.com/freestyle-voice/freestyle/pull/87)
- Add local whisper.cpp voice model support by @MathurAditya724 in [#75](https://github.com/freestyle-voice/freestyle/pull/75)

### Bug Fixes 🐛

- Fallback to REST transcription when OpenAI Realtime API is unsupported by @udaykakade25 in [#92](https://github.com/freestyle-voice/freestyle/pull/92)
- Cleanup LLM model selection and provider handling by @shikhargen in [#86](https://github.com/freestyle-voice/freestyle/pull/86)
- Refactor UsageBar to stacked label/bar layout by @udaykakade25 in [#76](https://github.com/freestyle-voice/freestyle/pull/76)
- Make ui reponsive in all pages by @shikhargen in [#77](https://github.com/freestyle-voice/freestyle/pull/77)
- Resolve stacked pill content getting cut off by window bounds by @MathurAditya724 in [#72](https://github.com/freestyle-voice/freestyle/pull/72)

### Other

- Redesign model picker page (plus a couple other small things) by @matteo8p in [#91](https://github.com/freestyle-voice/freestyle/pull/91)
- Fix/hotkey rebinding by @tigerisaac in [#85](https://github.com/freestyle-voice/freestyle/pull/85)

## 0.0.7

### New Features ✨

- Replace shell-based hotkey, paste, and mic detection with native platform binaries by @MathurAditya724 in [#50](https://github.com/freestyle-voice/freestyle/pull/50)
- Unified transcription provider factory with streaming support by @MathurAditya724 in [#48](https://github.com/freestyle-voice/freestyle/pull/48)
- Improve post-processing and add re-record during transcription by @MathurAditya724 in [#47](https://github.com/freestyle-voice/freestyle/pull/47)

### Bug Fixes 🐛

- Remove redundant subtext from formats page by @Akshatshukla-25 in [#69](https://github.com/freestyle-voice/freestyle/pull/69)
- Streaming pipeline — process before sending, resolve immediately by @MathurAditya724 in [#68](https://github.com/freestyle-voice/freestyle/pull/68)
- Opaque sticky headers and click-outside on model dropdowns by @tigerisaac in [#64](https://github.com/freestyle-voice/freestyle/pull/64)
- Remove scrollbar from today page timeline by @srirae in [#62](https://github.com/freestyle-voice/freestyle/pull/62)
- Wire streaming WebSocket commit flow for real-time transcription by @MathurAditya724 in [#61](https://github.com/freestyle-voice/freestyle/pull/61)
- Rewrite ElevenLabs WebSocket streaming to match actual API spec by @MathurAditya724 in [#60](https://github.com/freestyle-voice/freestyle/pull/60)
- Implement proper Sentry instrumentation for errors, traces, and telemetry by @MathurAditya724 in [#57](https://github.com/freestyle-voice/freestyle/pull/57)

### Documentation 📚

- Replace 'open source' with 'source-available' in README by @MathurAditya724 in [#59](https://github.com/freestyle-voice/freestyle/pull/59)

### Other

- Remove design folder by @matteo8p in [#67](https://github.com/freestyle-voice/freestyle/pull/67)
- Update the models and settings page by @matteo8p in [#65](https://github.com/freestyle-voice/freestyle/pull/65)
- [UI] Dictionary and formats page redesign by @matteo8p in [#54](https://github.com/freestyle-voice/freestyle/pull/54)
- [UI] New history page design by @matteo8p in [#51](https://github.com/freestyle-voice/freestyle/pull/51)

## 0.0.6

### Bug Fixes 🐛

- Externalize ws optional deps (bufferutil, utf-8-validate) by @MathurAditya724 in [a883af45](https://github.com/freestyle-voice/freestyle/commit/a883af455a3dc534b99dbaa0ccff402b9b0ab77d)
- Improve responsive layout across Today, Formats, and History sections by @udaykakade25 in [#44](https://github.com/freestyle-voice/freestyle/pull/44)

### Other

- Update electron.vite.config.ts by @MathurAditya724 in [0f43572f](https://github.com/freestyle-voice/freestyle/commit/0f43572fdf155719cdbcd4ace654a23e1e2b7c32)

## 0.0.5

- Update electron.vite.config.ts by @MathurAditya724 in [9dbb47e4](https://github.com/freestyle-voice/freestyle/commit/9dbb47e41e20b5476f832984f0610fe0a46af14e)

## 0.0.4

### New Features ✨

- Add MCP endpoint for dict, formats, and history tools by @MathurAditya724 in [#41](https://github.com/freestyle-voice/freestyle/pull/41)
- Add Windows cloud-only support by @udaykakade25 in [#25](https://github.com/freestyle-voice/freestyle/pull/25)
- Add Sentry error tracking to Electron main and renderer processes by @MathurAditya724 in [#33](https://github.com/freestyle-voice/freestyle/pull/33)
- Background update checking, auto-update setting, pill theme fix, paste race condition fix by @MathurAditya724 in [#26](https://github.com/freestyle-voice/freestyle/pull/26)

### Bug Fixes 🐛

- First-run pill disappearing, idle-timeout mic release, LLM reasoning leak by @MathurAditya724 in [#40](https://github.com/freestyle-voice/freestyle/pull/40)
- Critical state bugs — streaming callbacks, audio node leaks, dev-only logging by @MathurAditya724 in [#36](https://github.com/freestyle-voice/freestyle/pull/36)
- Reduce event-loop contention and release mic between sessions by @MathurAditya724 in [#35](https://github.com/freestyle-voice/freestyle/pull/35)
- Reduce main-process event-loop pressure to prevent typing lag on macOS by @MathurAditya724 in [#34](https://github.com/freestyle-voice/freestyle/pull/34)
- Populate audio_duration_ms so recording duration and WPM are tracked by @MathurAditya724 in [#32](https://github.com/freestyle-voice/freestyle/pull/32)

### Other

- README P2 by @matteo8p in [#29](https://github.com/freestyle-voice/freestyle/pull/29)
- Update README.md and CONTRIBUTING.md by @matteo8p in [#28](https://github.com/freestyle-voice/freestyle/pull/28)
- New home page design by @matteo8p in [#23](https://github.com/freestyle-voice/freestyle/pull/23)

