// Unit tests for the loupe filmstrip's window (src/lib/filmstrip.ts, stream E2): every frame within
// FILM_HALF of the current one is drawn, a long day never draws much more, and stepping one frame at a
// time moves the window only now and then. Run by `cargo xtask check`.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import ts from "typescript";

const src = readFileSync(fileURLToPath(new URL("../src/lib/filmstrip.ts", import.meta.url)), "utf8");
const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
const { FILM_HALF, filmWindow } = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

assert.deepEqual(filmWindow(9, 4), [0, 9], "a short day: every frame");
assert.deepEqual(filmWindow(0, 0), [0, 0]);
for (const n of [201, 202, 450, 3000]) {
  let moves = 0, last = null;
  for (let i = 0; i < n; i++) {
    const [a, b] = filmWindow(n, i);
    assert.ok(a >= 0 && b <= n && a <= Math.max(0, i - FILM_HALF) && b >= Math.min(n, i + FILM_HALF + 1), `n ${n}, i ${i}: [${a}, ${b})`);
    assert.ok(b - a <= 2 * FILM_HALF + 1 + FILM_HALF / 2, `n ${n}: at most ~${2 * FILM_HALF} frames drawn, not ${b - a}`);
    if (last && last[0] !== a) moves++;
    last = [a, b];
  }
  assert.ok(moves <= Math.ceil(n / (FILM_HALF / 2)), `n ${n}: the window moved ${moves} times`);
}
console.log("cull-test: filmstrip window ok");
