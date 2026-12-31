---
name: Openstyle Desktop Design Contract
canonicalRepo: https://github.com/Maheidem/openstyle-design-system
localSibling: ../openstyle-design-system
liveUiKit: https://maheidem.github.io/openstyle-design-system/
tokens: design-system.tokens.json
---

# DESIGN.md — Openstyle Desktop

> The canonical **Openstyle Design System** (shared across Openstyle Desktop, Openstyle Mobile, and future products) lives in [`Maheidem/openstyle-design-system`](https://github.com/Maheidem/openstyle-design-system) (local sibling `../openstyle-design-system`, live interactive UI Kit at **https://maheidem.github.io/openstyle-design-system/**).
> Pinned CI-safe token snapshot in this repo: [`design-system.tokens.json`](design-system.tokens.json).

Before proposing, prototyping, or modifying any UI under `apps/electron/src/renderer/` or `site/`:

1. Read [`.agents/skills/openstyle-design-system/SKILL.md`](.agents/skills/openstyle-design-system/SKILL.md) and [`design-system.tokens.json`](design-system.tokens.json) (W3C DTCG `2025.10`).
2. **Design System First:** Never invent one-off raw colors (`#...`, Tailwind `emerald-*` / `amber-*` / `yellow-*` / `red-*` / `sky-*`), shadows, or hand-rolled controls directly in screen files. If a new token or primitive is genuinely needed, define and validate it in `../openstyle-design-system` first (`node scripts/validate.mjs && node scripts/build.mjs`), then run `pnpm ds:sync`.
3. **Mandatory High-Fidelity Review Before Ship:** Any visible UI/UX change MUST be reviewed and approved by `openstyle-designsystem-keeper` (blocking gate; see "Governance of the Style ecosystem" in [`AGENTS.md`](AGENTS.md)) via **`pnpm review:web -- --lan`** (real renderer in browser with persistent comments in `.proto/review-comments.jsonl`, zero unresolved `blocker` comments) or `pnpm proto` before marking the PR ready to merge.
4. **Core Visual Fences ("Editorial Calm, Zero Panic"):**
   - **90% paper & ink:** Light `#F6F7F9` / `#FFFFFF` / `#1D2129` · Dark `#17181B` / `#1F2126` / `#E8E9EB`, `1px` hairline borders (`#CFD5DD` / `#3E434E`), zero resting card shadows.
   - **Typography:** `Space Grotesk` (Display `500`), `Urbanist` (Body/UI & `16.5px / 26px` transcript prose), `JetBrains Mono` (tabular timers, timestamps, eyebrows, mono badges).
   - **Coral Fence (`color.live.*`):** Exclusively for live recording signals (brand peak, pulsing `●` dot, 5-bar equalizer, live waveform tip, `■` stop square inside dark-ink primary buttons, compact `● AO VIVO` badge). Never full-width solid red/coral CTA buttons, never red-bordered cards, never download/job progress bars.
   - **Blue Fence (`color.focus.*`) & Single Focus Rule:** Exclusively for active playback highlight, scrubber/waveform focus, inline edit `1.5px` ring, deterministic progress bars, active nav/model pill, and multi-select. Never show two competing blue focuses simultaneously.
   - **Two Surface Modes:** Collection/index views use flat `10px` Cards; document/stream views (Meeting Detail, Live Recording) use open editorial flow on canvas.
   - **Desaturated editorial folders:** Folder accents avoid raw red/blue to never collide with Coral/Blue fences.
   - **Component-first:** Always use `@renderer/components/ui/*`; never `window.confirm()`, raw `<select>`/`<textarea>`, or un-tokenized notices.
5. **Verification Gate:** Run `pnpm ds:check` before committing and include the `## UI & Design System Verification` checklist in every UI PR body.
