// Lets node run the TypeScript source of the Electron app without a build step.
import { readFileSync } from "node:fs";
import {
  createRequire,
  registerHooks,
  stripTypeScriptTypes,
} from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const repo = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../../..",
);

// Node removes types, but it cannot read a field in the list of a constructor. TypeScript can, and it is slower.
const plain = (source) => {
  try {
    return stripTypeScriptTypes(source);
  } catch (error) {
    if (error.code !== "ERR_UNSUPPORTED_TYPESCRIPT_SYNTAX") throw error;
    const ts = createRequire(`${repo}/apps/server/package.json`)("typescript");
    const { ESNext: module } = ts.ModuleKind;
    const { ESNext: target } = ts.ScriptTarget;
    return ts.transpileModule(source, {
      compilerOptions: { module, target, verbatimModuleSyntax: true },
    }).outputText;
  }
};

registerHooks({
  load(url, context, next) {
    if (!/\/(apps|packages)\/.*\.ts$/.test(url)) return next(url, context);
    const source = readFileSync(fileURLToPath(url), "utf8");
    return {
      format: "module",
      source: plain(source),
      shortCircuit: true,
    };
  },
  resolve(specifier, context, next) {
    // The packages point to dist/. The source needs no build step.
    const own = /^@openstyle\/(\w+)$/.exec(specifier)?.[1];
    if (own)
      return next(
        pathToFileURL(`${repo}/packages/${own}/src/index.ts`).href,
        context,
      );
    try {
      return next(specifier, context);
    } catch (error) {
      if (error.code === "ERR_UNSUPPORTED_DIR_IMPORT")
        return next(`${specifier}/index.ts`, context);
      if (!/^\.\.?\/.*\.js$/.test(specifier)) throw error;
      return next(`${specifier.slice(0, -3)}.ts`, context);
    }
  },
});

registerHooks({
  resolve(name, context, next) {
    // The main process imports its own files without an ending. No test here starts a program, so
    // Electron itself is not needed.
    if (name === "electron") {
      const names = [
        ...["app", "BrowserWindow", "clipboard", "desktopCapturer", "dialog"],
        ...["globalShortcut", "ipcMain", "Menu", "nativeImage", "nativeTheme"],
        ...["net", "Notification", "powerMonitor", "protocol", "screen"],
        ...["session", "shell", "systemPreferences", "Tray", "utilityProcess"],
      ];
      const none = names.map((name) => `${name}={}`).join();
      const url = `data:text/javascript,export const ${none}`;
      return { url, shortCircuit: true };
    }
    const own =
      context.parentURL?.includes("/apps/electron/src/") &&
      /^\.\.?\/[^.]+$/.test(name);
    return next(own ? `${name}.ts` : name, context);
  },
});

/** A module of the main process of the Electron app. */
export const main = (file) => import(`${repo}/apps/electron/src/main/${file}`);
/** A module of apps/server/src/lib. */
export const server = (file) => import(`${repo}/apps/server/src/lib/${file}`);
export const vec0 = `${repo}/apps/electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib`;
