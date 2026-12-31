<!--
  Thanks for contributing! A few quick reminders before you submit.

  PR title must follow Conventional Commits, e.g.:
    fix: prevent duplicate settings requests
    feat(meetings): add summary templates
  Allowed types: feat, fix, docs, chore, refactor, test, ci, build, perf, style, revert
  It's used for the squash commit and the release changelog. A CI check enforces this.
-->

## Summary

<!-- What does this PR do and why? -->

## Checklist

- [ ] PR title follows [Conventional Commits](https://www.conventionalcommits.org/) (`type(scope): summary`)
- [ ] Ran `pnpm biome check .` (lint + formatting)
- [ ] Ran `pnpm --filter @openstyle/electron typecheck` (if touching the app)
- [ ] Ran `pnpm ds:check` (Design System tokens + WCAG + Ratchet baseline)

## UI & Design System Verification

<!-- Required by CI when apps/electron/src/renderer/** or site/** change. Delete or mark N/A if no visible UI changed. -->

- [ ] High-fidelity prototype / live web review approved (`pnpm review:web -- --lan` or `pnpm proto`) with 0 unresolved blocker comments
- [ ] Verified in both **Light** and **Dark** themes
- [ ] `pnpm ds:check` passed (and `design-system.baseline.json` tightened if legacy violations were removed)
