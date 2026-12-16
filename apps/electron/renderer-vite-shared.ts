import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const electronDir = dirname(fileURLToPath(import.meta.url));

export const workspaceAliases = {
  "@openstyle/sdk": resolve(electronDir, "../../packages/sdk/src/index.ts"),
  "@openstyle/server": resolve(electronDir, "../server/src/index.ts"),
  "@openstyle/utils": resolve(electronDir, "../../packages/utils/src/index.ts"),
  "@openstyle/validations": resolve(
    electronDir,
    "../../packages/validations/src/index.ts",
  ),
};

export const rendererSharedAliases = {
  ...workspaceAliases,
  "@renderer": resolve(electronDir, "src/renderer/src"),
  "@shared": resolve(electronDir, "src/shared"),
};

export const rendererSharedDefine = {
  "process.platform": JSON.stringify(process.platform),
};
