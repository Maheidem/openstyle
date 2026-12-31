// The hotkey rules of the Electron app: names, and the edges for random lines of the key listener.
import { registerHooks } from "node:module";
import { repo } from "./source.mjs";

// The class never starts a program here, so Electron itself is not needed. The main process imports
// its own files without an ending.
registerHooks({
  resolve(name, context, next) {
    if (name === "electron") {
      const url = "data:text/javascript,export const app={}";
      return { url, shortCircuit: true };
    }
    const own =
      context.parentURL?.includes("/apps/electron/src/") &&
      /^\.\.?\/[^.]+$/.test(name);
    return next(own ? `${name}.ts` : name, context);
  },
});
globalThis.__dirname = repo; // the build of the app gives it
const main = (file) => import(`${repo}/apps/electron/src/main/${file}`);
const { NativeKeyListener } = await main("key-listener.ts");
const { isValidAccelerator, normalizeAccelerator } =
  await main("hotkey-utils.ts");

const NAMES = `Control+Alt|ctrl + option+space|Fn|globe|cmd+k|RightOption|rightalt|RightCommand|rightcmd|mouse4|MouseButton5|
a|F5|f13|shift+f5|Alt++|+|control+|é+alt|Meta+Enter|esc+shift|CmdOrCtrl+del|super+x|rightmeta|Control+backspace|Shift+right|Tab|ctrl+ `;
const names = NAMES.split("|").map((name) => [
  name,
  normalizeAccelerator(name),
  isValidAccelerator(name),
]);

let seed = 7;
const random = (n) => {
  seed = (seed * 48271) % 2147483647;
  return seed % n;
};
const pick = (list) => list[random(list.length)];
const kinds = ["control", "option", "shift", "command"];
const rights = ["RightOption", "RightCommand", "RightControl", "RightShift"];
const some = () => kinds.filter(() => random(5) < 3).join(",");
const lines = [
  () => pick(["FN_DOWN", `FN_DOWN:${pick(kinds)}`]),
  () => "FN_UP",
  () => "wait",
  () => `RIGHT_MOD_DOWN:${pick(rights)}`,
  () => `RIGHT_MOD_UP:${pick(rights)}`,
  () => `MODIFIER_UP:${pick(kinds)}`,
  () => `FLAGS:${some()}`,
  () =>
    `KEY_${pick(["DOWN", "UP"])}:${pick(["Space", "K", "Return", "Delete"])}`,
  () =>
    `MOUSE_BUTTON_${pick(["DOWN", "UP"])}:${pick(["MouseButton4", "MouseButton5"])}`,
  () => pick(["READY", "KEY_DOWN:", "nonsense", "FLAGS"]),
];
const hotkeys =
  "Control+Alt|Fn|Fn+Control|RightAlt|RightOption|RightCommand|Control+Alt+Space|Command+K|Alt+Backspace|Shift+Return|MouseButton4|Control+MouseButton5|Shift|Fn+Space".split(
    "|",
  );

// The wait of 50 ms ends when the line "wait" says so.
let timer = null;
globalThis.setTimeout = (run) => {
  timer = run;
  return run;
};
globalThis.clearTimeout = (run) => {
  if (timer === run) timer = null;
};
Object.defineProperty(process, "platform", { value: "darwin" });

const runs = hotkeys.flatMap((hotkey) =>
  Array.from({ length: 20 }, () => {
    timer = null;
    let edges = [];
    const listener = new NativeKeyListener({
      hotkey,
      onKeyDown: () => edges.push("down"),
      onKeyUp: () => edges.push("up"),
    });
    let last = "";
    const steps = Array.from({ length: 250 }, () => {
      // Fn alone needs the wait right after it, which is rare in random lines.
      const line = last === "FN_DOWN" && random(2) ? "wait" : pick(lines)();
      last = line;
      edges = [];
      if (line === "wait") {
        const run = timer;
        timer = null;
        run?.();
      } else listener.handleLine(line);
      return [line, edges.join(" then ")];
    });
    return { hotkey, steps };
  }),
);
process.stdout.write(JSON.stringify({ names, runs }));
