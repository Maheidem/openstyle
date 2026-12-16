# CLAUDE.md

This project keeps its agent instructions in [`AGENTS.md`](AGENTS.md).

Please read [`AGENTS.md`](AGENTS.md) for project context, including long-term
knowledge ([`.lore.md`](.lore.md)) and the internal engineering specs & audits
in [`specs/`](specs/).

## Mandatory Design System & High-Fidelity Review Enforcement

Before proposing, prototyping, or modifying any visible UI under `apps/electron/src/renderer/` or `site/`:

1. Read [`DESIGN.md`](DESIGN.md) and [`.agents/skills/openstyle-design-system/SKILL.md`](.agents/skills/openstyle-design-system/SKILL.md).
2. Consult the pinned Design System snapshot in [`design-system.tokens.json`](design-system.tokens.json) (canonical repo: `../openstyle-design-system`). If a needed token, component, or state is missing, define and validate it there first, then run `pnpm ds:sync`.
3. Every visible UI/UX change MUST be reviewed in high fidelity via `pnpm review:web -- --lan` (or `pnpm proto` for small single-screen mockups) in both Light and Dark themes before marking the PR ready to merge, and the PR body MUST fill `## UI & Design System Verification`.
4. Before committing any UI change, run `pnpm ds:check` (enforced in `.husky/pre-commit` and CI).
