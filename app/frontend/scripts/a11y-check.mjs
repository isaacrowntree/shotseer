// Static accessibility rules over the frontend's styles (stream F), run by `cargo xtask check` beside
// svelte-check (which already fails on Svelte's own a11y warnings) and the token contrast check
// (scripts/tokens.mjs). What axe-core can't see on one screen:
//   - text sizes come from the type scale (rem), so Settings › Text size reaches every word (WCAG 1.4.4),
//     and nothing is smaller than --step--2;
//   - radii are the three tokens (D7);
//   - a focus style never just removes the outline (WCAG 2.4.7): it must leave a ring, a border or a
//     background in its place (a container focused only to pass focus on says `/* focus moves into it */`);
//   - colours are tokens, never a raw accent violet that the other theme can't read (D7);
//   - every `svelte-ignore a11y_*` says why, in brackets after the codes;
//   - motion uses Safelight's tokens (--t-quick, --t-glide, --t-zoom, --t-dissolve, --t-pulse, --t-spin): a `transition` or
//     `animation` never names its own ms/s (0s is fine; a spinner or other endless loader whose rule says
//     `/* motion: loader */` keeps its own beat), so every duration is tuned in one place;
//   - messages have one owner (ADR 0030): a caught error is never shown as `String(e)` / `${e}` (it's a
//     Problem: `say.fail(action, e)` or `problemText(e)` word it), and nothing but lib/messages.svelte.ts
//     builds a toast (`showToast`, `app.toast =`);
//   - size changes are answered through lib/observe.ts (`onResize`: once per frame, so no observer loops).
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../src", import.meta.url));
const files = [];
(function walk(d) {
  for (const n of readdirSync(d)) {
    const p = join(d, n);
    if (statSync(p).isDirectory()) walk(p);
    else if (/\.(svelte|css)$/.test(n)) files.push(p);
  }
})(root);

/** The CSS of a file (a component's <style>, or the whole stylesheet) with the line it starts on. */
function css(path, src) {
  if (path.endsWith(".css")) return [{ text: src, line: 1 }];
  const out = [];
  for (const m of src.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)) out.push({ text: m[1], line: src.slice(0, m.index).split("\n").length });
  return out;
}

/** Files with motion not on the tokens yet, until they're moved over (the motion rule skips them). */
const MOTION_LATER = new Set([
]);
const MOTION = /^(transition|animation)(-duration|-delay)?$/;

const problems = [];
const SMALLEST_REM = 0.6875; // --step--2
for (const path of files) {
  const src = readFileSync(path, "utf8");
  const rel = relative(root, path);
  for (const block of css(path, src)) {
    // Rules: selector { declarations } (no nesting in this codebase; @media blocks' rules are found too).
    for (const m of block.text.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      const selector = m[1].trim().split("\n").pop().trim();
      const body = m[2];
      const line = block.line + block.text.slice(0, m.index + m[0].indexOf("{")).split("\n").length - 1;
      const at = `${rel}:${line} ${selector}`;
      for (const d of body.split(";")) {
        const [prop, ...rest] = d.split(":");
        const p = prop?.trim(), v = rest.join(":").trim();
        if (!p || !v) continue;
        if (p === "font-size" || p === "font") {
          const size = p === "font-size" ? v : (/(?:^|\s)((?:\d*\.)?\d+(?:px|rem|em|%)|var\(--step[^)]*\)|calc\([^)]*\))(?:\/[\d.]+)?\s/.exec(`${v} `)?.[1] ?? "");
          if (/\d(px|pt)\b/.test(size) && !path.endsWith("global.css")) problems.push(`${at}: font size in ${size} doesn't grow with Settings › Text size: use var(--step-…) or rem`);
          const rem = /^([\d.]+)rem$/.exec(size);
          if (rem && +rem[1] < SMALLEST_REM) problems.push(`${at}: ${size} is below --step--2 (${SMALLEST_REM}rem), the smallest text`);
        }
        if (p === "border-radius" && !/^(var\(--r[123]\)|99px|50%|0|inherit)( |$)/.test(v)) problems.push(`${at}: border-radius ${v}: use var(--r1|r2|r3) (3/6/10 px), 99px or 50%`);
        if (/^outline$/.test(p) && /^(none|0)$/.test(v) && /:focus(?!-within)/.test(selector) && !/background|box-shadow|border|focus moves into it/.test(body))
          problems.push(`${at}: removes the focus outline without another visible focus (WCAG 2.4.7)`);
        if (MOTION.test(p) && !MOTION_LATER.has(rel) && !body.includes("motion: loader")) {
          const bare = v.replace(/var\(--[\w-]+\)/g, "").match(/(?<![\w.-])(?:\d*\.)?\d+m?s\b/g)?.filter((t) => !/^0*\.?0+m?s$/.test(t));
          if (bare?.length) problems.push(`${at}: ${p} ${v}: use the motion tokens (--t-quick/--t-glide/--t-zoom/--t-dissolve/--t-pulse/--t-spin), not ${bare.join(", ")}`);
        }
        if (/oklch\(0\.[5-7]\d* 0\.1[2-5]\d* (28\d|29\d)/.test(v) && !/(global|phone)\.css$/.test(path)) problems.push(`${at}: raw accent ${v}: use --accent / --accent-text / --stage-accent (D7)`);
      }
    }
  }
  for (const m of src.matchAll(/svelte-ignore ((?:a11y_\w+[, ]*)+)(.*?)-->/g)) {
    if (!/^\(.+\)\s*$/.test(m[2].trim())) problems.push(`${rel}:${src.slice(0, m.index).split("\n").length}: svelte-ignore ${m[1].trim()} without a reason in brackets`);
  }
}

// Messages (ADR 0030): over the scripts too.
const code = [];
(function walk(d) {
  for (const n of readdirSync(d)) {
    const p = join(d, n);
    if (statSync(p).isDirectory()) walk(p);
    else if (/\.(svelte|ts)$/.test(n) && !/bindings\.ts$|messages\.svelte\.ts$|\.gen\.ts$/.test(n)) code.push(p);
  }
})(root);
const RAW_ERROR = /String\((e|err|error|why)\)|\$\{(e|err|error)\}|\b(e|err|error) as string\b/;
const OWN_TOAST = /\bshowToast\(|\bapp\.toast\s*=|\bthis\.toast\s*=/;
for (const path of code) {
  const rel = relative(root, path);
  if (rel.startsWith("phone/")) continue; // the phone PWA has its own small status line
  readFileSync(path, "utf8").split("\n").forEach((l, i) => {
    if (RAW_ERROR.test(l)) problems.push(`${rel}:${i + 1}: a caught error shown raw: use say.fail(action, e) or problemText(e) (ADR 0030)`);
    if (/new ResizeObserver\(/.test(l) && !rel.endsWith("observe.ts")) problems.push(`${rel}:${i + 1}: a ResizeObserver of its own: use onResize from lib/observe.ts (once per frame, no observer loops)`);
    if (OWN_TOAST.test(l)) problems.push(`${rel}:${i + 1}: a toast built here: use say.note/done/offer/fail from lib/messages.svelte.ts (ADR 0030)`);
  });
}

if (problems.length) {
  console.error(`a11y-check: ${problems.length} problem(s):\n  ${problems.join("\n  ")}`);
  process.exit(1);
}
console.log(`a11y-check: ${files.length} files: type scale, radii, focus styles, colours, motion tokens, messages and a11y ignores are in order${MOTION_LATER.size ? ` (motion not checked yet in ${[...MOTION_LATER].join(", ")})` : ""}`);
