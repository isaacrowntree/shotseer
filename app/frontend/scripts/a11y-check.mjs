// Static accessibility rules over the frontend's styles (stream F), run by `cargo xtask check` beside
// svelte-check (which already fails on Svelte's own a11y warnings) and the token contrast check
// (scripts/tokens.mjs). What axe-core can't see on one screen:
//   - text sizes come from the type scale (rem), so Settings › Text size reaches every word (WCAG 1.4.4),
//     and nothing is smaller than --step--2;
//   - radii are the three tokens (D7);
//   - a focus style never just removes the outline (WCAG 2.4.7): it must leave a ring, a border or a
//     background in its place (a container focused only to pass focus on says `/* focus moves into it */`);
//   - colours are tokens, never a raw amber that the light theme can't read (D7);
//   - every `svelte-ignore a11y_*` says why, in brackets after the codes.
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
        if (/oklch\(0\.(7\d|8\d) 0\.1[45]\d? (6\d|7\d)/.test(v) && !path.endsWith("global.css")) problems.push(`${at}: raw amber ${v}: use --accent / --accent-text (D7)`);
      }
    }
  }
  for (const m of src.matchAll(/svelte-ignore ((?:a11y_\w+[, ]*)+)(.*?)-->/g)) {
    if (!/^\(.+\)\s*$/.test(m[2].trim())) problems.push(`${rel}:${src.slice(0, m.index).split("\n").length}: svelte-ignore ${m[1].trim()} without a reason in brackets`);
  }
}

if (problems.length) {
  console.error(`a11y-check: ${problems.length} problem(s):\n  ${problems.join("\n  ")}`);
  process.exit(1);
}
console.log(`a11y-check: ${files.length} files: type scale, radii, focus styles, colours and a11y ignores are in order`);
