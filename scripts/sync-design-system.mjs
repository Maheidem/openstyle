#!/usr/bin/env node
/**
 * Sync pinned design-system.tokens.json from sibling ../openstyle-design-system repo.
 * CI never runs this script; CI validates against the committed design-system.tokens.json.
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const dsDir =
  process.env.OPENSTYLE_DESIGN_SYSTEM_DIR ||
  path.resolve(rootDir, "../openstyle-design-system");
const srcTokens = path.join(dsDir, "tokens/tokens.json");
const validateScript = path.join(dsDir, "scripts/validate.mjs");
const destTokens = path.join(rootDir, "design-system.tokens.json");

if (!fs.existsSync(srcTokens)) {
  console.error(`ERROR: Could not find sibling Design System repo at ${dsDir}`);
  console.error(
    "Clone Maheidem/openstyle-design-system next to this repo or set OPENSTYLE_DESIGN_SYSTEM_DIR.",
  );
  process.exit(1);
}

if (fs.existsSync(validateScript)) {
  execFileSync(process.execPath, [validateScript], { stdio: "inherit" });
}

fs.copyFileSync(srcTokens, destTokens);
console.log(`✓ Synced design-system.tokens.json from ${srcTokens}`);
