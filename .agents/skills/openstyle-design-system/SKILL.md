---
name: openstyle-design-system
description: Mandatory cross-agent workflow for enforcing the shared Openstyle Design System v1.0 and requiring High-Fidelity Prototype / Web Review validation before building or merging visible UI in Openstyle Desktop (apps/electron/src/renderer and site/). Applies identically to Antigravity/Gemini, Claude Code, Pi, and Codex.
---

# Openstyle Design System & Mandatory Review Workflow (Desktop)

Every visible UI or UX change in **Openstyle Desktop** (`apps/electron/src/renderer/**`, `site/**`) MUST follow this tool-agnostic workflow across **Antigravity (Gemini)**, **Claude Code**, **Pi**, and **Codex**.

---

## Step 1 — Design System First (Before Proposing or Writing UI)

1. Read [`DESIGN.md`](../../../DESIGN.md) and [`design-system.tokens.json`](../../../design-system.tokens.json) (pinned snapshot of `Maheidem/openstyle-design-system`).
2. When the sibling repo `../openstyle-design-system` is available locally and a change genuinely requires a new token, icon, or component state:
   - Update `../openstyle-design-system` **first** (`tokens/tokens.json`, `components/`, `icons/`).
   - Validate and rebuild it:
     ```bash
     node ../openstyle-design-system/scripts/validate.mjs && node ../openstyle-design-system/scripts/build.mjs
     ```
   - Sync the pinned snapshot into `openstyle`:
     ```bash
     pnpm ds:sync
     ```
3. Never hardcode raw hex colors, raw Tailwind palette hues (`emerald-*`, `amber-*`, `yellow-*`, `red-*`, `sky-*`, etc.), `window.confirm()`, or hand-rolled `<select>` / `<textarea>` controls inside screen files.

---

## Step 2 — Mandatory High-Fidelity Validation Before Merge

Visible UI/UX changes require the approval of `openstyle-designsystem-keeper` **in Light and Dark themes** with realistic fictional data. This gate blocks. `style-ecosystem-orchestrator` approves scope, PR and merge ("Governance of the Style ecosystem" in [`AGENTS.md`](../../../AGENTS.md)):

- **Multi-screen, interactive, or Design System changes:** run the real renderer in the browser via:
  ```bash
  pnpm review:web -- --lan
  ```
  Share the tokenized LAN URL with the reviewer. All review comments persist in `.proto/review-comments.jsonl` (gitignored). Before marking a PR ready to merge, resolve all open `blocker` comments (inspect `.proto/review-comments.jsonl` or run `pnpm review:export`).
- **Small targeted single-screen mockups:** `pnpm proto` (`specs/proto-tool.md`) is also an accepted validation path.

---

## Step 3 — Deterministic Guardrails & Ratchet Discipline

Before committing or marking any UI PR ready:

```bash
pnpm ds:check
pnpm biome check .
pnpm --filter @openstyle/electron typecheck
pnpm run knip
```

- `pnpm ds:check` runs in `< 0.5s`, executes automatically in `.husky/pre-commit` and GitHub Actions (`Checks`), and enforces:
  1. Sibling `../openstyle-design-system/tokens/tokens.json` sync (when present locally).
  2. W3C DTCG schema + WCAG 2.1 AA/AAA Light & Dark contrast checks on `design-system.tokens.json`.
  3. **Ratchet Baseline (`design-system.baseline.json`):** any new violation in any file fails immediately. Whenever your PR removes legacy violations, lower the numbers in `design-system.baseline.json` to permanently lock the win toward `0`.

---

## Step 4 — PR Verification Section (CI-Enforced for UI PRs)

When a PR modifies `apps/electron/src/renderer/**` or `site/**`, the PR body MUST include a completed `## UI & Design System Verification` section (see `.github/PULL_REQUEST_TEMPLATE.md`) recording:
- `pnpm ds:check` passed (and Ratchet tightened if legacy violations were fixed)
- High-Fidelity Review (`pnpm review:web` or `pnpm proto`) approved by `openstyle-designsystem-keeper`
- Both **Light** and **Dark** themes verified
