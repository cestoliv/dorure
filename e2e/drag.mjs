// Lifts the view FROM with a long press and drops it on the view TO. Both are ids. X and Y say where
// in TO, from 0 to 1, by default in its middle. A flow has no step for this, because its swipe does
// not wait for the lift, and its touches take only points, which differ between devices.
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// The finger stands still for this long before its first move, so that the long press wins over the
// scroll. Android needs 400 ms. Change it here when iOS needs longer.
const HOLD_MS = 800;

const { ARGENT_DEVICE_ID, FROM, TO, X = "0.5", Y = "0.5" } = process.env;
const cli = join(
  dirname(fileURLToPath(import.meta.url)),
  "../node_modules/@swmansion/argent/dist/cli.js",
);

function argent(tool, args) {
  const input = JSON.stringify({ udid: ARGENT_DEVICE_ID, ...args });
  const output = execFileSync(process.execPath, [cli, "run", tool, "--json", "--args", input]);
  return JSON.parse(output);
}

const { tree } = argent("e2e-tree");

function point(id, x, y) {
  // An id with a space is in quotes.
  const line = tree.split("\n").find((l) => l.includes(` id=${id} `) || l.includes(` id="${id}" `));
  const frame = line?.match(/\(([-\d.]+),([-\d.]+),([-\d.]+),([-\d.]+)\)/);
  if (!frame) throw new Error(`${id} is not on the screen`);
  const [left, top, width, height] = frame.slice(1).map(Number);
  return { x: left + width * x, y: top + height * y };
}

const from = point(FROM, 0.5, 0.5);
const to = point(TO, Number(X), Number(Y));
const steps = 20;
const path = Array.from({ length: steps }, (_, i) => ({
  type: "Move",
  x: from.x + ((to.x - from.x) * (i + 1)) / steps,
  y: from.y + ((to.y - from.y) * (i + 1)) / steps,
  delayMs: 25,
}));
argent("gesture-custom", {
  events: [
    { type: "Down", ...from },
    { type: "Move", ...from, delayMs: HOLD_MS },
    ...path,
    // The finger rests, so that the app knows the last place before the drop.
    { type: "Move", ...to, delayMs: 300 },
    { type: "Up", ...to },
  ],
});
