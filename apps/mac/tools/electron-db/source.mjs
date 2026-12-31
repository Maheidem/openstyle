// Lets node run the TypeScript source of the Electron app without a build step.
import { readFileSync } from "node:fs";
import { registerHooks, stripTypeScriptTypes } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const repo = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../../..",
);

registerHooks({
  load(url, context, next) {
    // Node removes types, but cannot read a field in the list of a constructor. No test here needs
    // that field.
    if (!url.endsWith("/server-models.ts")) return next(url, context);
    const source = readFileSync(fileURLToPath(url), "utf8");
    return {
      format: "module",
      source: stripTypeScriptTypes(source.replace("readonly code:", "code:")),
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
      if (!/^\.\.?\/.*\.js$/.test(specifier)) throw error;
      return next(`${specifier.slice(0, -3)}.ts`, context);
    }
  },
});

/** A module of apps/server/src/lib. */
export const server = (file) => import(`${repo}/apps/server/src/lib/${file}`);
export const vec0 = `${repo}/apps/electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib`;
