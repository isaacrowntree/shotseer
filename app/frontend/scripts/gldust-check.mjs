// The preview's spot placement (lib/gpu/spots.ts) against values the Rust renderer pins
// (src/dust/remove.rs, tests::reference_placement). Run by `cargo test` when node is installed
// (dust::remove::tests::typescript_placement_matches); by hand: node app/frontend/scripts/gldust-check.mjs
import { registerHooks } from "node:module";
// The frontend imports its modules without an extension (as Vite resolves them): resolve ./x to ./x.ts.
registerHooks({ resolve: (spec, ctx, next) => (/^\.\.?\//.test(spec) && !/\.[cm]?[jt]s$/.test(spec) ? next(spec + ".ts", ctx) : next(spec, ctx)) });
const { spotTexels, cutoff, toUpright, vecUpright, fromUpright, viewToSensor, sensorToView, radiusInView, sourceOffset } = await import("../src/lib/gpu/spots.ts");

const fail = (m) => { console.error("gldust-check: " + m); process.exit(1); };
const near = (a, b, e, what) => { if (!(Math.abs(a - b) <= e)) fail(`${what}: ${a} vs ${b}`); };

const spot = { x: 0.25, y: 0.1, r: 0.01, hard: 2, depth: 0.6, auto: true,
  heal: { dx: 0.02, dy: -0.01, reach: 1.3, gain: [0.1, -0.05, 0.02], grad: [0.03, -0.04] } };
const { data, count } = spotTexels([spot], 400, 300, 6);
if (count !== 1) fail(`count ${count}`);
// (cx, cy, r, a), (hard, rc, reach, 0), (offX, offY, gradX, gradY), (gainR, gainG, gainB, 0)
const want = [360, 75, 4, 0.9162907, 2, 1.771108, 1.3, 0, 4, 8, 0.04, 0.03, 0.1, -0.05, 0.02, 0];
want.forEach((v, i) => near(data[i], v, 1e-4, `texel ${i}`));
near(cutoff(0.9162907, 2), 1.771108, 1e-5, "cutoff");
// Orientation maps agree with dust::to_upright / remove::vec_upright for all eight.
const up = { 1: [0.25, 0.1], 2: [0.75, 0.1], 3: [0.75, 0.9], 4: [0.25, 0.9], 5: [0.1, 0.25], 6: [0.9, 0.25], 7: [0.9, 0.75], 8: [0.1, 0.75] };
for (const [o, [x, y]] of Object.entries(up)) {
  const [ux, uy] = toUpright(0.25, 0.1, +o);
  near(ux, x, 1e-9, `upright ${o} x`); near(uy, y, 1e-9, `upright ${o} y`);
  // A vector is the difference of two mapped points.
  const [bx, by] = toUpright(0.35, 0.3, +o), [vx, vy] = vecUpright(0.1, 0.2, +o);
  near(bx - ux, vx, 1e-9, `vec ${o} x`); near(by - uy, vy, 1e-9, `vec ${o} y`);
}
// Sanitising as Spot::sanitize: NaN position dropped, values clamped, a heal without reach dropped.
const s2 = spotTexels([{ ...spot, x: NaN }, { ...spot, depth: 5, hard: 99, heal: { ...spot.heal, reach: 0 } }], 400, 300, 1);
if (s2.count !== 1) fail("NaN spot kept");
near(s2.data[3], -Math.log(1 - 0.98), 1e-4, "depth clamp"); near(s2.data[4], 6, 0, "hard clamp"); near(s2.data[6], 0, 0, "no heal");
// Placing spots by hand (J5-11): the view ⇄ the sensor, through orientation, lens, straighten, crop.
for (let o = 1; o <= 8; o++) {
  const [ux, uy] = toUpright(0.3, 0.7, o), [x, y] = fromUpright(ux, uy, o);
  near(x, 0.3, 1e-12, `fromUpright ${o} x`); near(y, 0.7, 1e-12, `fromUpright ${o} y`);
}
const flat = { w: 3000, h: 2000, orientation: 1, angle: 0, crop: null, lens: null };
let [px, py] = viewToSensor(flat, 0.25, 0.5); near(px, 0.25, 1e-12, "plain x"); near(py, 0.5, 1e-12, "plain y");
[px, py] = viewToSensor({ ...flat, crop: [0.5, 0, 0.5, 1] }, 0.5, 0.5); near(px, 0.75, 1e-12, "crop x"); near(py, 0.5, 1e-12, "crop y");
// Portrait shown upright (orientation 6): the view's top-left is the sensor's bottom-left.
[px, py] = viewToSensor({ ...flat, w: 2000, h: 3000, orientation: 6 }, 0, 0); near(px, 0, 1e-12, "o6 x"); near(py, 1, 1e-12, "o6 y");
// The centre stays the centre whatever the angle; a lens of 1.1× magnification samples 10 % further out.
[px, py] = viewToSensor({ ...flat, angle: 7 }, 0.5, 0.5); near(px, 0.5, 1e-9, "angle centre x"); near(py, 0.5, 1e-9, "angle centre y");
const lens = { lut: Array.from({ length: 64 }, () => [1.1, 1.1, 1.1, 1]), center: [0.5, 0.5] };
[px, py] = viewToSensor({ ...flat, lens }, 0.75, 0.5); near(px, 0.5 + 0.25 * 1.1, 1e-9, "lens x"); near(py, 0.5, 1e-9, "lens y");
// Every combination goes there and back.
const bent = { lut: Array.from({ length: 64 }, (_, i) => { const m = 1 + 0.08 * (i / 63) ** 2; return [m, m, m, 1]; }), center: [0.52, 0.47] };
for (const o of [1, 3, 6, 8]) for (const angle of [0, -3, 11.5]) for (const crop of [null, [0.1, 0.2, 0.6, 0.5]]) for (const l of [null, bent]) {
  const v = { w: o >= 5 ? 2000 : 3000, h: o >= 5 ? 3000 : 2000, orientation: o, angle, crop, lens: l };
  for (const [u, q] of [[0.5, 0.5], [0.1, 0.9], [0.83, 0.21]]) {
    const [sx, sy] = viewToSensor(v, u, q), [bu, bq] = sensorToView(v, sx, sy);
    near(bu, u, 1e-6, `round trip u (o ${o}, ${angle}°, crop ${!!crop}, lens ${!!l})`); near(bq, q, 1e-6, "round trip q");
  }
}
near(radiusInView(flat, 0.01), 0.01, 1e-12, "radius"); near(radiusInView({ ...flat, crop: [0, 0, 0.5, 0.5] }, 0.01), 0.02, 1e-12, "radius cropped");
const [odx, ody] = sourceOffset(0.3, 0.2, 0.32, 0.23, 1.5); near(odx, 0.02, 1e-12, "source dx"); near(ody, 0.02, 1e-12, "source dy");
console.log("gldust-check: ok");
