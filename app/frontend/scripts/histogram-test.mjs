// Unit tests for the histogram window's maths (src/lib/histogram.ts, after LightCraft's
// raster::histogram and its panel's zones). Run by `cargo xtask check`.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import ts from "typescript";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const src = readFileSync(here("../src/lib/histogram.ts"), "utf8");
const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
const H = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

const px = (...list) => Uint8ClampedArray.from(list.flatMap((p) => [...p, 255]));

// Half black, half white: LightCraft's counts_and_stats.
let h = H.count(px([0, 0, 0], [0, 0, 0], [255, 255, 255], [255, 255, 255]));
assert.equal(h.total, 4);
assert.equal(h.r[0], 2);
assert.equal(h.luma[255], 2, "white's luma is 255 (54 + 183 + 19 = 256)");
assert.deepEqual(H.clipping(h), { low: 0.5, high: 0.5 });
assert.deepEqual(H.warnColour(h.highCh), [255, 255, 255], "all three clip: white");

// One channel clipped: the warning takes its colour; red and green: yellow.
h = H.count(px([255, 120, 40], [10, 20, 30]));
assert.deepEqual(H.warnColour(h.highCh), [255, 0, 0]);
assert.equal(H.warnColour(h.lowCh), null, "nothing at black");
assert.equal(H.clipping(h).high, 0.5);
assert.deepEqual(H.warnColour(H.count(px([255, 255, 9])).highCh), [255, 255, 0]);

// One stray clipped pixel among 100k doesn't light a warning; 0.01% does. Words name the channels.
{
  const many = new Uint8ClampedArray(100_000 * 4).fill(128);
  many.set([255, 128, 128, 255], 0);
  assert.equal(H.warnColour(H.count(many).highCh), null, "one stray pixel stays quiet");
  for (let i = 0; i < 10; i++) many.set([255, 255, 128, 255], i * 4);
  assert.deepEqual(H.warnColour(H.count(many).highCh), [255, 255, 0], "10 in 100k lights it");
  assert.equal(H.clipWords({ r: true, g: true, b: false }), "red and green");
  assert.equal(H.clipWords({ r: true, g: true, b: true }), "all three channels");
}

// The overlay: white in any channel red, black in any channel blue, the rest clear; each switch alone.
const data = px([255, 200, 200], [5, 0, 90], [128, 128, 128]);
let out = new Uint8ClampedArray(data.length);
H.clipMask(data, out, true, true);
assert.deepEqual([...out.slice(0, 4)], [255, 0, 0, 255]);
assert.deepEqual([...out.slice(4, 8)], [0, 90, 255, 255]);
assert.equal(out[11], 0, "mid-grey is clear");
out = new Uint8ClampedArray(data.length);
H.clipMask(data, out, false, true);
assert.equal(out[7], 0, "shadows off: black stays clear");

// Heights: softened, linear, the three channels against one scale; a heap at the ends never flattens the rest.
const bins = new Uint32Array(256); bins[0] = 1e6; bins[128] = 1600; bins[200] = 800;
const [hr, hg] = H.heights([bins, new Uint32Array(256)]);
assert.equal(hr[0], 1, "the end is capped at full height");
assert.ok(hr[128] > 0.9 && hr[128] <= 1, String(hr[128]));
assert.ok(Math.abs(hr[200] / hr[128] - 0.5) < 1e-6, "linear: half the pixels, half the height");
assert.ok(hr[127] > 0 && hr[127] < hr[128], "softened into its neighbours");
assert.equal(hg[128], 0);

// Lightroom's colours for a column: grey where all three are, then the two left, then the one alone.
assert.deepEqual(H.bands(0.2, 0.5, 0.9), [[0, 0.2, H.SHADES.all], [0.2, 0.5, H.SHADES.gb], [0.5, 0.9, H.SHADES.b]]);
assert.deepEqual(H.bands(0.7, 0.7, 0.1), [[0, 0.1, H.SHADES.all], [0.1, 0.7, H.SHADES.rg]]);
assert.deepEqual(H.bands(0.4, 0, 0.6).map((b) => b[2]), [H.SHADES.rb, H.SHADES.b], "no grey where a channel is empty");
assert.deepEqual(H.bands(0.3, 0.3, 0.3), [[0, 0.3, H.SHADES.all]]);
assert.deepEqual(H.bands(0, 0, 0), []);

// Zones: Lightroom's regions, Highlights taking the Whites band too.
for (const [fx, id] of [[0, "blacks"], [0.14, "blacks"], [0.15, "shadows"], [0.5, "exposure"], [0.65, "highlights"], [0.99, "highlights"], [1, "highlights"]])
  assert.equal(H.zoneAt(fx)?.id, id, String(fx));
for (const off of [-0.01, 1.01, NaN]) assert.equal(H.zoneAt(off), null);

// A drag across the whole plot sweeps the whole range; Shift a tenth; clamped; steps.
const ev = { min: -4, max: 4, step: 0.05 }, bl = { min: -100, max: 100, step: 1 };
assert.equal(H.dragged(ev, 0, 25.6, 256, false), 0.8);
assert.equal(H.dragged(bl, 0, 256, 256, false), 100);
assert.equal(H.dragged(bl, 0, 1000, 256, false), 100);
assert.ok(Math.abs(H.dragged(bl, 0, 25.6, 256, true) - 2) < 1e-9);
assert.equal(H.dragged(bl, 5, 20, 0, false), 5, "no width: unchanged");
assert.equal(H.quantized(ev, 0.454), 0.45);
assert.equal(H.quantized(bl, 20.6), 21);
assert.equal(H.quantized(bl, NaN), 0);

console.log("histogram: ok");
