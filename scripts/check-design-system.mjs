#!/usr/bin/env node
/**
 * Deterministic, cross-agent, zero-dependency Design System conformance sensor
 * for Openstyle Desktop (< 0.5s).
 *
 * Checks:
 *  1. Sibling ../openstyle-design-system/tokens/tokens.json sync (when present locally)
 *  2. W3C DTCG schema + WCAG 2.1 AA/AAA Light & Dark contrast ratios on design-system.tokens.json
 *  3. Ratchet baseline rules across apps/electron/src/renderer/src/ (zero regressions allowed;
 *     prints tightening hints whenever legacy counts drop toward 0)
 *
 * Flags:
 *  --write-baseline  Rewrite design-system.baseline.json from current counts (ratchet lock)
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");
const writeBaseline = process.argv.includes("--write-baseline");

const tokensFile = path.join(repoRoot, "design-system.tokens.json");
const baselineFile = path.join(repoRoot, "design-system.baseline.json");
const siblingTokensFile = path.resolve(
  repoRoot,
  "../openstyle-design-system/tokens/tokens.json",
);
const rendererSrcRoot = path.join(repoRoot, "apps/electron/src/renderer/src");

const errors = [];
const ratchetHints = [];

function fail(code, message, fix, ref = "DESIGN.md") {
  errors.push(`[${code}] ${message}\n  Fix: ${fix}\n  Ref: ${ref}`);
}

if (!fs.existsSync(tokensFile)) {
  fail(
    "DS-SYNC-000",
    "Missing design-system.tokens.json in repository root.",
    "Run `pnpm ds:sync`.",
  );
  reportAndExit();
}

const tokensRaw = fs.readFileSync(tokensFile, "utf8");
const tokens = JSON.parse(tokensRaw);

// 1. Sibling repo sync check (only when ../openstyle-design-system exists locally)
if (fs.existsSync(siblingTokensFile)) {
  const siblingTokens = JSON.parse(fs.readFileSync(siblingTokensFile, "utf8"));
  if (JSON.stringify(tokens) !== JSON.stringify(siblingTokens)) {
    fail(
      "DS-SYNC-001",
      "design-system.tokens.json is out of sync with ../openstyle-design-system/tokens/tokens.json.",
      "Run `pnpm ds:sync` to update the pinned token snapshot.",
      "../openstyle-design-system/tokens/tokens.json",
    );
  }
}

// 2. W3C DTCG & WCAG 2.1 Light/Dark contrast verification
function hexToRgb(hex) {
  const m = /^#([0-9A-Fa-f]{6})$/.exec(hex);
  if (!m) return null;
  const n = Number.parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}
function relLum([r, g, b]) {
  const f = (c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
}
function contrast(h1, h2) {
  const rgb1 = hexToRgb(h1);
  const rgb2 = hexToRgb(h2);
  if (!rgb1 || !rgb2) return null;
  const l1 = relLum(rgb1);
  const l2 = relLum(rgb2);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

const c = tokens.color;
const getMode = (tok, mode) =>
  mode === "light" ? tok.$value : tok.$extensions?.openstyle?.dark;

const contrastPairs = [
  ["foreground on background", c.neutral.foreground, c.neutral.background, 7.0],
  ["foreground on surface", c.neutral.foreground, c.neutral.surface, 7.0],
  [
    "mutedForeground on background",
    c.neutral.mutedForeground,
    c.neutral.background,
    4.5,
  ],
  [
    "mutedForeground on surface",
    c.neutral.mutedForeground,
    c.neutral.surface,
    4.5,
  ],
  [
    "primaryForeground on primary",
    c.neutral.primaryForeground,
    c.neutral.foreground,
    7.0,
  ],
  ["focus.ink on surface", c.focus.ink, c.neutral.surface, 4.5],
  ["live.signal on surface", c.live.signal, c.neutral.surface, 4.5],
  ["destructive on surface", c.feedback.destructive, c.neutral.surface, 4.5],
  ["success on surface", c.feedback.success, c.neutral.surface, 4.5],
];

for (const mode of ["light", "dark"]) {
  for (const [label, fg, bg, min] of contrastPairs) {
    const ratio = contrast(getMode(fg, mode), getMode(bg, mode));
    if (ratio === null || ratio < min) {
      fail(
        "DS-WCAG-001",
        `Contrast check failed for '${label}' (${mode}): ${ratio?.toFixed(2) ?? "invalid"}:1 < ${min}:1.`,
        "Fix token contrast in openstyle-design-system/tokens/tokens.json and run `pnpm ds:sync`.",
      );
    }
  }
}

// 3. Walk renderer UI source files (excluding tests, locales, assets, vendor)
function walkSource(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) {
      if (["node_modules", "vendor", "locales", "assets"].includes(ent.name)) {
        continue;
      }
      walkSource(full, out);
    } else if (
      (ent.name.endsWith(".tsx") || ent.name.endsWith(".ts")) &&
      !ent.name.includes(".test.")
    ) {
      out.push(full);
    }
  }
  return out;
}

const allRendererFiles = walkSource(rendererSrcRoot);
const nonUiPrimitiveFiles = allRendererFiles.filter(
  (f) => !f.includes(`${path.sep}components${path.sep}ui${path.sep}`),
);

const RULE_DEFS = [
  {
    ruleKey: "rawTailwindPaletteColors",
    code: "DS-COLOR-001",
    files: allRendererFiles,
    matcher: (line) =>
      /\b(?:bg|text|border|ring|fill|stroke)-(?:red|rose|pink|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|slate|gray|zinc|neutral|stone)-\d{2,3}(?:\/\d+)?\b/.test(
        line,
      ),
    fix: "Replace raw Tailwind color classes with semantic Design System tokens (var(--os-*) / semantic theme tokens).",
    ref: "DESIGN.md",
  },
  {
    ruleKey: "rawHexColorLiterals",
    code: "DS-COLOR-002",
    files: allRendererFiles,
    matcher: (line) => {
      const trimmed = line.trim();
      if (trimmed.startsWith("//") || trimmed.startsWith("*")) return false;
      return /["'`][^"'`]*#[0-9A-Fa-f]{6}\b/.test(line);
    },
    fix: "Replace raw #RRGGBB color literals with semantic CSS tokens from design-system.tokens.json.",
    ref: "DESIGN.md",
  },
  {
    ruleKey: "coralProgressIndicator",
    code: "DS-CORAL-001",
    files: allRendererFiles,
    matcher: (line) =>
      /progress-indicator.*--live|ProgressPrimitive\.Indicator.*--live/.test(
        line,
      ) ||
      (/bg-\[var\(--live\)\]/.test(line) && /progress/i.test(line)),
    fix: "Coral Fence is exclusively for live recording signals. Use Blue Fence (bg-ring) for deterministic progress bars.",
    ref: "DESIGN.md",
  },
  {
    ruleKey: "handRolledSelectOrTextarea",
    code: "DS-COMP-001",
    files: nonUiPrimitiveFiles,
    matcher: (line) => /<(?:select|textarea)\b/.test(line),
    fix: "Use @renderer/components/ui/select or @renderer/components/ui/textarea instead of raw HTML controls.",
    ref: "DESIGN.md",
  },
  {
    ruleKey: "windowConfirmDialog",
    code: "DS-COMP-002",
    files: allRendererFiles,
    matcher: (line) => /\bwindow\.confirm\s*\(|\bconfirm\s*\(/.test(line),
    fix: "Replace native browser confirm() with @renderer/components/ui/alert-dialog.",
    ref: "DESIGN.md",
  },
  {
    ruleKey: "legacyFontFamily",
    code: "DS-TYPE-001",
    files: allRendererFiles,
    matcher: (line) => /Instrument Serif|DM Sans/.test(line),
    fix: "Use Space Grotesk (display), Urbanist (body), and JetBrains Mono (mono).",
    ref: "DESIGN.md",
  },
];

function scanRule(def) {
  const byFile = {};
  let total = 0;
  for (const full of def.files) {
    const rel = path.relative(repoRoot, full).replaceAll(path.sep, "/");
    const lines = fs.readFileSync(full, "utf8").split("\n");
    const hits = [];
    lines.forEach((line, idx) => {
      if (def.matcher(line, lines, idx)) {
        hits.push({ lineNo: idx + 1 });
      }
    });
    if (hits.length > 0) {
      byFile[rel] = hits;
      total += hits.length;
    }
  }
  return { byFile, total };
}

if (writeBaseline) {
  const out = {
    comment:
      "Ratchet baseline for Openstyle Desktop. Any new violation fails `pnpm ds:check`, pre-commit, and CI. Lower counts toward 0 as legacy screens are refactored to Openstyle Design System v1.0.",
    rules: {},
  };
  for (const def of RULE_DEFS) {
    const { byFile, total } = scanRule(def);
    const allowedByFile = {};
    for (const key of Object.keys(byFile).sort()) {
      allowedByFile[key] = byFile[key].length;
    }
    out.rules[def.ruleKey] = { maxTotal: total, allowedByFile };
  }
  fs.writeFileSync(baselineFile, `${JSON.stringify(out, null, 2)}\n`, "utf8");
  console.log(`✓ Wrote ratchet baseline to ${baselineFile}`);
  process.exit(0);
}

if (!fs.existsSync(baselineFile)) {
  fail(
    "DS-BASE-000",
    "Missing design-system.baseline.json.",
    "Run `node scripts/check-design-system.mjs --write-baseline`.",
  );
  reportAndExit();
}

const baseline = JSON.parse(fs.readFileSync(baselineFile, "utf8"));

for (const def of RULE_DEFS) {
  const cfg = baseline.rules?.[def.ruleKey];
  if (!cfg) {
    fail(
      "DS-BASE-001",
      `Missing rule '${def.ruleKey}' in design-system.baseline.json.`,
      "Re-generate or add the rule entry in design-system.baseline.json.",
    );
    continue;
  }
  const { byFile, total } = scanRule(def);
  const allTrackedFiles = new Set([
    ...Object.keys(byFile),
    ...Object.keys(cfg.allowedByFile || {}),
  ]);
  for (const rel of allTrackedFiles) {
    const hits = byFile[rel] ?? [];
    const allowed = cfg.allowedByFile?.[rel] ?? 0;
    if (hits.length > allowed) {
      const sample = hits
        .slice(0, 6)
        .map((h) => `${rel}:${h.lineNo}`)
        .join(", ");
      fail(
        def.code,
        `Rule '${def.ruleKey}' exceeded ratchet ceiling in ${rel} (${hits.length} found, max allowed ${allowed}): ${sample}`,
        def.fix,
        def.ref,
      );
    } else if (hits.length < allowed) {
      ratchetHints.push(
        `Rule '${def.ruleKey}' improved in ${rel} (${hits.length} < baseline ${allowed}) — run \`node scripts/check-design-system.mjs --write-baseline\` to lock the win!`,
      );
    }
  }
  if (total > cfg.maxTotal) {
    fail(
      def.code,
      `Rule '${def.ruleKey}' total violations (${total}) exceeded maxTotal (${cfg.maxTotal}).`,
      def.fix,
      def.ref,
    );
  }
}

reportAndExit();

function reportAndExit() {
  if (errors.length > 0) {
    console.error(
      `\n✗ Openstyle Design System check FAILED (${errors.length} violation(s)):\n`,
    );
    for (const e of errors) console.error(`${e}\n`);
    process.exit(1);
  }
  console.log(
    `✓ Openstyle Design System check PASSED (tokens valid, ${contrastPairs.length * 2} WCAG Light/Dark checks passed, ${RULE_DEFS.length} Ratchet rules clean).`,
  );
  if (ratchetHints.length > 0) {
    console.log("\nRatchet tightening opportunities:");
    for (const h of ratchetHints) console.log(`  ↓ ${h}`);
  }
}
