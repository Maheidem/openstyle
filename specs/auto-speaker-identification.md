# Automatic Speaker Identification (3-Layer Pipeline)

## Goal

Make automatic speaker identification accurate, multilingual, and fast across repeat meetings without requiring extra model downloads or cloud services.

## Architecture

### Layer 1 — Local Voiceprints (FluidAudio 256-dim Embeddings)

1. **`fluidaudio-diarize --with-embeddings`:**
   - FluidAudio's `OfflineDiarizerManager` already computes 256-dimensional speaker embeddings (`DiarizationResult.speakerDatabase: [String: [Float]]?` and `TimedSpeakerSegment.embedding`).
   - With `--with-embeddings`, stdout emits `{ "segments": [DiarSegmentOut], "embeddings": { "<speakerId>": [Float] } }` (L2-normalized per-cluster centroids). Without the flag, stdout stays the legacy `[DiarSegmentOut]` array for backward compatibility.
2. **Per-meeting cluster storage (`meeting_speaker_embeddings`):**
   - `applyDiarization()` persists each normalized label's (`"1"`, `"2"`, ...) L2-normalized Float32 embedding (`BLOB`, 1024 bytes) and total `speech_ms`.
   - Keeping per-meeting embeddings allows retroactive enrollment whenever the user confirms a speaker days later without re-running diarization.
3. **Cross-meeting voiceprint library (`speaker_voiceprints`):**
   - When a user confirms a `display_name` on a speaker (`patchMeetingSpeaker`), any cluster embedding(s) for that label (and labels merged into it) with `speech_ms >= 5000` are merged into `speaker_voiceprints` via a speech-duration-weighted L2-normalized running centroid.
4. **Matching (`runAutoSpeakerId`):**
   - Runs automatically after `applyDiarization()` on every unconfirmed label with `speech_ms >= 3000`.
   - Computes cosine similarity against `speaker_voiceprints`, adds bounded contextual boosts (`+0.05` if the person is a calendar attendee on this meeting; `+0.03` if confirmed in the same folder before), and solves optimal 1-to-1 assignment via the Hungarian algorithm so two clusters never claim the same person.
   - **Auto-apply:** raw cosine `>= 0.68`, boosted score `>= 0.70`, and margin over 2nd-best `>= 0.06` → sets `display_name`, `auto_assigned = 1`, `auto_source = 'voiceprint'`, `auto_confidence = rawCosine`.
   - **Suggestion:** raw cosine `>= 0.56` → writes `suggested_name`, `suggested_kind = 'name'`, `suggested_evidence = 'Voice match (XX%)'`.

### Layer 2 — Deterministic Calendar 1-on-1

- When a meeting has **exactly 1** distinct `Them` label and the linked calendar event has **exactly 1** non-owner attendee (filtering out `owner_name`), auto-apply `display_name = attendee`, `auto_assigned = 1`, `auto_source = 'calendar_1on1'`, `auto_confidence = 1.0`.

### Layer 3 — Upgraded LLM `identifySpeakers` + `verifyEvidence`

- **Include `"Me"` segments + ±1 neighbor turns** in `selectCandidates()` so addressed-as cues spoken by the user (`"Thanks, José"`, `"Filip, can you share?"`) and the immediately following speaker turn are visible to the LLM.
- **Pass calendar attendees, `owner_name`, and folder regulars** to `buildIdentifySystemPrompt()` as grounded candidate lists (never to guess blindly; never assign `owner_name` to a `Them` label).
- **Multilingual cues (EN/PT/ES/FR/DE)** in both `CUE_PATTERN` and `verifyEvidence.looksSelfIdentifying()`.
- **Calendar-grounded deduction in `verifyEvidence`:** allow a proposal whose name is an exact match in `prepared.attendeeNames` to pass even when the name string is not literally inside the single quote (e.g. elimination or role-to-attendee matching), while keeping strict `name_not_in_quote` rejection for non-attendee names and rejecting `ownerName` on any `Them` label.

### Auto-Applied Provenance & UI

- `meeting_speakers` gains `auto_assigned` (`0 | 1`), `auto_source` (`'voiceprint' | 'calendar_1on1' | null`), and `auto_confidence` (`REAL | null`).
- Human-confirmed names (`confirmed_at IS NOT NULL`) are never overwritten by auto-assignment.
- The UI surfaces a subtle `Auto` indicator on auto-assigned speaker chips/dialog rows; clicking Confirm/Rename/Clear immediately converts it to a human-confirmed (or cleared) entry and updates the voiceprint library.
