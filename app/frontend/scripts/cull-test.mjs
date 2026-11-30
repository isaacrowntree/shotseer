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

// Stream DESKUI: the loupe's zoom (src/lib/zoom.ts): levels, stepping, the point kept under the pointer,
// and the full-size estimate; the Show filter (src/lib/flagfilter.ts) the day and the month share.
const load = async (file) => {
  const code = readFileSync(fileURLToPath(new URL(`../src/lib/${file}`, import.meta.url)), "utf8");
  const out = ts.transpileModule(code, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
  return import(`data:text/javascript;base64,${Buffer.from(out).toString("base64")}`);
};
const z = await load("zoom.ts");
const close = (a, b, msg) => assert.ok(Math.abs(a - b) < 1e-6, `${msg}: ${a} ≠ ${b}`);
// A 6000×4000 photo in a 1200×800 view on a 2× screen: Fit shows it at 1200 css px = 2400 screen px.
const img = { w: 6000, h: 4000 }, view = { w: 1200, h: 800 };
close(z.fitK(img, view, 2), 0.4, "fit");
close(z.fillK(img, { w: 1200, h: 600 }, 2), 0.4, "fill is the larger side's");
assert.equal(z.levelLabel(1), "1:1");
assert.equal(z.levelLabel(0.5), "50%");
assert.equal(z.levelLabel("fill"), "Fill");
assert.equal(z.percent(1), "100%");
// Stepping goes through the levels in order of size, Fit at the bottom; Fill between where it falls.
assert.equal(z.stepLevel(0.4, 1, 0.4, 0.6), 0.5);
assert.equal(z.stepLevel(0.5, 1, 0.4, 0.6), "fill");
assert.equal(z.stepLevel(0.6, 1, 0.4, 0.6), 1);
assert.equal(z.stepLevel(1, 1, 0.4, 0.6), 2);
assert.equal(z.stepLevel(3, 1, 0.4, 0.6), 3, "3:1 is the top");
assert.equal(z.stepLevel(1, -1, 0.4, 0.6), "fill");
assert.equal(z.stepLevel(0.5, -1, 0.4, 0.6), "fit");
assert.equal(z.stepLevel(0.7, -1, 0.4, 0.6), "fill", "between levels, down goes to the one below");
assert.equal(z.levelAt(1.005, 0.4, 0.6), 1);
assert.equal(z.levelAt(1.3, 0.4, 0.6), null);
// The point clicked stays under the pointer: scroll for it, then read it back.
const size = { w: 3000, h: 2000 };
for (const [f, at] of [[[0.3, 0.4], [400, 300]], [[0.5, 0.5], [600, 400]], [[0.9, 0.1], [1100, 100]]]) {
  const sc = z.scrollFor(f, at, size, view);
  const back = z.fractionAt(at, sc, size, view);
  close(back[0], f[0], "x under the pointer"); close(back[1], f[1], "y under the pointer");
}
// Near an edge it can't scroll past the picture: clamped.
assert.deepEqual(z.scrollFor([0, 0], [600, 400], size, view), [0, 0]);
assert.deepEqual(z.scrollFor([1, 1], [600, 400], size, view), [1800, 1200]);
// Smaller than the view (Fill on one side, 50%): centred, nothing to scroll.
assert.deepEqual(z.scrollFor([0.5, 0.5], [600, 400], { w: 1000, h: 600 }, view), [0, 0]);
close(z.fractionAt([600, 400], [0, 0], { w: 1000, h: 600 }, view)[0], 0.5, "centred picture's middle");
// object-fit: contain
assert.deepEqual(z.contained({ left: 0, top: 0, width: 300, height: 100 }, 1.5), { left: 75, top: 0, width: 150, height: 100 });
// The full size before it loads: a 2560 render of a larger photo scales by the last ratio; a smaller one is its own size.
assert.deepEqual(z.estimateFull({ w: 2560, h: 1707 }, 6000 / 2560), { w: 6000, h: 4001 });
assert.deepEqual(z.estimateFull({ w: 2000, h: 2000 }, 2.3), { w: 2000, h: 2000 });

const ff = await load("flagfilter.ts");
const shotOf = (edited = false) => ({ edited });
const m = (flag, rating = 0) => ({ flag, rating, label: null });
assert.equal(ff.passes("picks", shotOf(), m("pick")), true);
assert.equal(ff.passes("picks", shotOf(), m(null)), false);
assert.equal(ff.passes("rejects", shotOf(), m("reject")), true);
assert.equal(ff.passes("unflagged", shotOf(), m("pick")), false);
assert.equal(ff.passes("rated", shotOf(), m(null, 3)), true);
assert.equal(ff.passes("edited", shotOf(true), m(null)), true);
assert.equal(ff.passes("suggested", shotOf(), m(null), true), true);
assert.equal(ff.passes("suggested", shotOf(), m("pick"), true), false, "a flagged photo is no longer a suggestion");
assert.equal(ff.monthFilter.get("photos:2026-11"), "all");
ff.monthFilter.set("photos:2026-11", "picks");
assert.equal(ff.monthFilter.get("photos:2026-11"), "picks");
console.log("cull-test: zoom levels and the Show filter ok");
