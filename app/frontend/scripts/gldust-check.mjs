// The preview's spot placement (lib/gldust.ts) against values the Rust renderer pins
// (src/dust/remove.rs, tests::reference_placement). Run by `cargo test` when node is installed
// (dust::remove::tests::typescript_placement_matches); by hand: node app/frontend/scripts/gldust-check.mjs
import { spotTexels, cutoff, toUpright, vecUpright } from "../src/lib/gldust.ts";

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
console.log("gldust-check: ok");
