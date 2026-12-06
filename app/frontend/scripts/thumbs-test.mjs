// Unit tests for how grid tiles ask the thumbnail server (src/lib/thumbsrc.ts; the server's lanes are
// src/thumbs.rs `Class::from_request`). Run by `cargo xtask check`.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import ts from "typescript";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const load = (p) => {
  const js = ts.transpileModule(readFileSync(here(p), "utf8"), { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
  return import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);
};
const T = await load("../src/lib/thumbsrc.ts");

// A Retina screen's tiles ask for the 1280 rung; small tiles on a plain screen for 400.
assert.equal(T.tileRung(300, 2), 1280);
assert.equal(T.tileRung(260, 1), 400);
assert.equal(T.tileRung(600, 1), 1280);

// The lane, the retry and the stamp, in the order the server reads them.
assert.equal(T.thumbQuery("grid", 0), "&p=grid");
assert.equal(T.thumbQuery("grid", 2), "&p=grid&r=2");
assert.equal(T.thumbQuery("edit", 0, "ab12"), "&p=edit&e=ab12");
assert.equal(T.thumbQuery(), "");

// The owner's report (blank tiles until opened): the tile's own address names the grid's lane, so a
// 1280 px tile never lands in the loupe's 4-place lane.
const tile = readFileSync(here("../src/components/Tile.svelte"), "utf8");
assert.match(tile, /thumbUrl\(shot\.thumb, rung, "grid", retry\)/, "a grid tile asks in the grid's lane");

// A cancelled tile asks again after a growing pause (never at once into the same full lane), then gives up.
const waits = [];
for (let n = 0; T.retryDelay(n) !== null; n++) waits.push(T.retryDelay(n));
assert.ok(waits.length >= 4, `retries enough to outlast a full lane: ${waits}`);
assert.ok(waits[0] > 0, "the first retry waits too");
assert.ok(waits.every((w, i) => i === 0 || w > waits[i - 1]), `each wait longer: ${waits}`);
assert.ok(waits.reduce((a, b) => a + b, 0) >= 3000, "a few seconds in all, a lane's worth of rendering");

console.log("thumbs-test: ok");
