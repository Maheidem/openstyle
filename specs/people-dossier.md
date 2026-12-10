# Living Person Dossier (`People v3`)

## Goal

Turn the local **People** voiceprint directory into a grounded, incremental **living dossier** for each identified person — capturing their role, expertise, communication style/preferences, open loops (both theirs and yours), and user-pinned notes — 100% locally on the user's Mac.

## Product Rules

1. **Default ON, transparent in Onboarding**:
   - New setting `people_dossier_auto_enabled` (`"true"` | `"false"`, default `"true"`).
   - Existing users automatically get incremental updates without manual setup.
   - First-run Onboarding (inside the Enhance step) shows a clear toggle (default ON) so new users opt in consciously.
2. **Grounded, never hallucinated**:
   - Every generated bullet in Expertise, Style, and Open Loops MUST cite one or more `[M#]` meeting tags from the input notes.
   - Items are resolved back to real meeting IDs + titles so the user can click any citation to jump straight to that meeting.
3. **No personality guessing from 1 meeting**:
   - On the 1st meeting with a person, only **Role & Context**, **Expertise**, and **Open Loops** are populated.
   - **Communication Style & Preferences** is populated only once the person has **2+ meetings** (`meetingCount >= 2`).
4. **Incremental & idempotent**:
   - Triggered automatically (debounced, best-effort, fail-closed) after a meeting summary is saved (`workflow/nodes/save.ts`), when `people_dossier_auto_enabled !== "false"`.
   - Computes a SHA-256 `input_hash` over the person's existing dossier + meeting summaries + representative quotes; unchanged inputs skip the LLM call unless `force = true`.
   - Also triggerable on demand via **Refresh dossier** in the People detail pane.
5. **User always has final say**:
   - `user_notes` (pinned manual notes) are NEVER overwritten by the LLM.
   - Dismissing any AI-generated item records its normalized key in `dismissed_keys_json` so future incremental refreshes never re-add it.

## Data Model (`SCHEMA_VERSION = 64`)

Table `person_dossiers`:
- `voiceprint_id TEXT PRIMARY KEY REFERENCES speaker_voiceprints(id) ON DELETE CASCADE`
- `input_hash TEXT NOT NULL DEFAULT ''`
- `role_summary TEXT NOT NULL DEFAULT ''`
- `expertise_json TEXT NOT NULL DEFAULT '[]'`
- `style_json TEXT NOT NULL DEFAULT '[]'`
- `open_loops_theirs_json TEXT NOT NULL DEFAULT '[]'`
- `open_loops_yours_json TEXT NOT NULL DEFAULT '[]'`
- `user_notes TEXT NOT NULL DEFAULT ''`
- `dismissed_keys_json TEXT NOT NULL DEFAULT '[]'`
- `meeting_count_processed INTEGER NOT NULL DEFAULT 0`
- `generated_at INTEGER`
- `updated_at INTEGER NOT NULL`

## API Surface (`/api/voiceprints`)

- `GET /api/voiceprints/:id/detail` — includes `dossier: PersonDossierView | null`.
- `POST /api/voiceprints/:id/dossier/refresh` — runs `generatePersonDossier(db, id, { force: true })` and returns `{ dossier }`.
- `PATCH /api/voiceprints/:id/dossier/notes` — updates `{ userNotes }` and returns `{ dossier }`.
- `POST /api/voiceprints/:id/dossier/dismiss` — removes `{ section, itemId }` and remembers its normalized key in `dismissed_keys_json`.

## UI Surface

- **People detail pane (`pages/people.tsx`)**: Living Dossier card with Refresh button, Role summary, 2-column Open Loops (Theirs / Yours), Expertise & Communication Style with clickable meeting citations and per-item dismiss, and Pinned Notes editor.
- **Onboarding (`pages/onboarding/enhance-step.tsx`)**: secondary switch for automatic person identification & living profiles (default ON).
