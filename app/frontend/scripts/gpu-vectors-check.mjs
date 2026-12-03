// The GPU preview's uniforms (lib/gpu/uniforms.ts) against Rust's (develop::gpu::uniforms): every case
// src/develop/gpu/tests.rs writes to lib/gpu/vectors.gen.json must come out the same here. Run by
// `cargo xtask check` after the Rust tests; by hand: node app/frontend/scripts/gpu-vectors-check.mjs
import { readFileSync } from "node:fs";
import { registerHooks } from "node:module";

// The frontend imports its modules without an extension (as Vite resolves them): resolve ./x to ./x.ts.
registerHooks({
  resolve(spec, ctx, next) {
    if (/^\.\.?\//.test(spec) && !/\.[cm]?[jt]s$|\.json$/.test(spec)) {
      try { return next(spec + ".ts", ctx); } catch { /* not a .ts module */ }
    }
    return next(spec, ctx);
  },
});
const { plan } = await import("../src/lib/gpu/uniforms.ts");

const cases = JSON.parse(readFileSync(new URL("../src/lib/gpu/vectors.gen.json", import.meta.url), "utf8"));
const errors = [];
const same = (a, b, at) => {
  if (typeof b === "number") {
    if (typeof a !== "number" || !(Math.abs(a - b) <= 1e-4 + 1e-4 * Math.abs(b))) errors.push(`${at}: ${a} (TypeScript) vs ${b} (Rust)`);
  } else if (Array.isArray(b)) {
    if (!Array.isArray(a) || a.length !== b.length) errors.push(`${at}: ${JSON.stringify(a)} vs ${JSON.stringify(b)}`);
    else b.forEach((x, i) => same(a[i], x, `${at}[${i}]`));
  } else if (b && typeof b === "object") {
    if (!a || typeof a !== "object") { errors.push(`${at}: ${JSON.stringify(a)} vs an object`); return; }
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) same(a[k], b[k], `${at}.${k}`);
  } else if (a !== b) errors.push(`${at}: ${JSON.stringify(a)} vs ${JSON.stringify(b)}`);
};
cases.forEach((c, i) => same(plan(c.edit, c.source), c.plan, `case ${i}`));
if (errors.length) {
  console.error(`gpu-vectors-check: lib/gpu/uniforms.ts differs from develop::gpu::uniforms\n  ${errors.slice(0, 30).join("\n  ")}`);
  process.exit(1);
}
console.log(`gpu-vectors-check: ok (${cases.length} cases)`);
