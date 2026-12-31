// Lets node run the TypeScript source of the Electron app without a build step.
import { registerHooks } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const repo = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../../..",
);

registerHooks({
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
