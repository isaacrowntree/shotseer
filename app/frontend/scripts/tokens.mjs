// The colour and size tokens (D7 in docs/plans/ui-decisions.md), once: this table writes the token block at
// the top of src/styles/global.css (dark, light by the OS setting, light by Settings), and checks every
// pair the UI draws text or a state with against WCAG 2.2 AA in both themes (1.4.3 text 4.5:1, 1.4.11
// non-text 3:1). Stream F.
//
//   node scripts/tokens.mjs           write the block
//   node scripts/tokens.mjs --check   fail if the block is stale or a pair is below its ratio (cargo xtask check)
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** [dark, light]; one value: the same in both. Colours are oklch(L C H [/ alpha]). */
export const COLOURS = {
  // Surround: the grid and loupe sit on a neutral 0.20 grey, the chrome (sidebar, panels) on 0.235 (D7).
  bg: ["oklch(0.200 0.003 260)", "oklch(0.955 0.002 260)"],
  panel: ["oklch(0.235 0.003 260)", "oklch(0.925 0.003 260)"],
  raised: ["oklch(0.275 0.004 260)", "oklch(0.985 0.002 260)"],
  well: ["oklch(0.175 0.003 260)", "oklch(0.885 0.003 260)"],
  /** Dividers: decoration only (never the only edge of a control: that's --control-border). */
  line: ["oklch(0.330 0.004 260)", "oklch(0.840 0.004 260)"],
  /** The edge of a field, a button, a switch, a checkbox: ≥ 3:1 against what it sits on (1.4.11). */
  "control-border": ["oklch(0.560 0.006 260)", "oklch(0.570 0.006 260)"],
  fg: ["oklch(0.940 0.004 90)", "oklch(0.220 0.005 260)"],
  muted: ["oklch(0.740 0.006 260)", "oklch(0.450 0.006 260)"],
  /** The quietest text there is (hints, counts): still 4.5:1 on every surface. */
  faint: ["oklch(0.680 0.006 260)", "oklch(0.480 0.006 260)"],
  /** The brand's ultraviolet (Burst) is for the primary action, your Pick, the selection and focus only (D7). */
  accent: ["oklch(0.760 0.125 292)", "oklch(0.560 0.150 290)"],
  /** The accent as text or a thin line on the chrome (the light theme's fill is too pale for that). */
  "accent-text": ["oklch(0.760 0.125 292)", "oklch(0.500 0.155 290)"],
  "accent-ink": ["oklch(0.200 0.050 290)", "oklch(0.990 0.005 290)"],
  "accent-soft": ["oklch(0.760 0.125 292 / 0.16)", "oklch(0.560 0.150 290 / 0.16)"],
  /** "One copy only" and other not-yet-safe states: orange, apart from the violet of picks and focus. */
  warn: ["oklch(0.780 0.140 55)", "oklch(0.490 0.130 50)"],
  /** "Suggested" (a suggested pick ◆, a suggested edit): cool and quiet, never the violet of your own pick. */
  suggest: ["oklch(0.780 0.070 235)", "oklch(0.480 0.090 240)"],
  ok: ["oklch(0.760 0.120 155)", "oklch(0.460 0.115 155)"],
  danger: ["oklch(0.720 0.160 28)", "oklch(0.500 0.175 28)"],
  /** The focus ring: opaque, ≥ 3:1 on every surface (on the stage: --stage-focus). */
  focus: ["oklch(0.760 0.125 292)", "oklch(0.500 0.155 290)"],
  // The stage under a photo (loupe, Edit, Compare): neutral and dark in both themes, so the photo's
  // colours read the same whatever the chrome is.
  stage: "oklch(0.190 0 0)",
  "stage-raised": "oklch(0.260 0 0)",
  "stage-well": "oklch(0.150 0 0)",
  "stage-fg": "oklch(0.930 0 0)",
  "stage-muted": "oklch(0.740 0 0)",
  "stage-line": "oklch(0.560 0 0)",
  "stage-focus": "oklch(0.760 0.125 292)",
  /** The accent drawn on the stage or over a photo (the pick's disc, the loupe's stamp): the dark theme's
   *  violet whatever the chrome's theme, since the light theme's is too dark to read on a dark ground. */
  "stage-accent": "oklch(0.760 0.125 292)",
  "stage-accent-ink": "oklch(0.200 0.050 290)",
  "stage-accent-soft": "oklch(0.760 0.125 292 / 0.16)",
  /** States drawn on the stage: the dark theme's, whatever the chrome's theme. */
  "stage-ok": "oklch(0.760 0.120 155)",
  "stage-warn": "oklch(0.780 0.140 55)",
  "stage-danger": "oklch(0.720 0.160 28)",
  "stage-suggest": "oklch(0.780 0.070 235)",
  /** Chips and badges over a photo: a dark scrim under light text. */
  scrim: "oklch(0.150 0 0 / 0.78)",
  "scrim-fg": "oklch(0.960 0 0)",
};

/** Sizes: one type scale (--step--2 is the smallest text there is) and three radii. */
export const SIZES = {
  "step--2": "0.6875rem",
  "step--1": "0.75rem",
  "step-0": "0.8125rem",
  "step-1": "0.9375rem",
  "step-2": "1.25rem",
  "step-3": "1.625rem",
  r1: "3px",
  r2: "6px",
  r3: "10px",
  /** The hit area every control reaches (WCAG 2.5.8). */
  target: "24px",
};

/** What is drawn on what, and the ratio it needs: text 4.5 (1.4.3), states and edges 3 (1.4.11). */
const TEXT = ["fg", "muted", "faint"];
const SURFACES = ["bg", "panel", "raised", "well"];
export const PAIRS = [
  ...TEXT.flatMap((t) => SURFACES.map((s) => [t, s, 4.5])),
  ...SURFACES.map((s) => ["accent-text", s, 4.5]),
  ...SURFACES.map((s) => ["danger", s, 4.5]),
  ...SURFACES.map((s) => ["ok", s, 4.5]),
  ...SURFACES.map((s) => ["warn", s, 4.5]),
  ...SURFACES.map((s) => ["suggest", s, 4.5]),
  ["accent-ink", "accent", 4.5],
  ...SURFACES.map((s) => ["control-border", s, 3]),
  ...[...SURFACES, "accent-soft"].map((s) => ["focus", s, 3]),
  ["stage-focus", "stage", 3],
  ["stage-focus", "stage-raised", 3],
  ["stage-fg", "stage", 4.5],
  ["stage-muted", "stage", 4.5],
  ["stage-fg", "stage-raised", 4.5],
  ["stage-muted", "stage-raised", 4.5],
  ["stage-muted", "stage-well", 4.5],
  ["stage-line", "stage-well", 3],
  ["stage-line", "stage-raised", 3],
  ["stage-line", "stage", 3],
  ...["stage-ok", "stage-warn", "stage-danger", "stage-suggest"].flatMap((c) => [[c, "stage", 4.5], [c, "stage-raised", 4.5]]),
  ["scrim-fg", "scrim", 4.5],
  ["stage-accent", "scrim", 3],
  ["stage-accent", "stage", 3],
  ["stage-accent", "stage-raised", 3],
  ["stage-accent-ink", "stage-accent", 4.5],
  ["stage-suggest", "scrim", 3],
  ["stage-danger", "scrim", 3],
  // Checkboxes, radios and the switch's on state are neutral (the accent is only for picks, focus and the primary action).
  ...SURFACES.map((s) => ["fg", s, 3]),
  ["bg", "fg", 3],
];

// ---------- colour maths (OKLCH → sRGB → WCAG relative luminance) ----------

function parse(c) {
  const m = /^oklch\(\s*([\d.]+)\s+([\d.]+)\s+([\d.]+)\s*(?:\/\s*([\d.]+))?\s*\)$/.exec(c);
  if (!m) throw new Error(`not an oklch() colour: ${c}`);
  return { L: +m[1], C: +m[2], H: +m[3], a: m[4] == null ? 1 : +m[4] };
}
/** OKLCH → gamma-encoded sRGB in 0…1 (clamped), as a browser paints it. */
function srgb({ L, C, H }) {
  const h = (H * Math.PI) / 180, A = C * Math.cos(h), B = C * Math.sin(h);
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  const lin = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
  return lin.map((v) => {
    v = Math.min(1, Math.max(0, v));
    return v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055;
  });
}
const luminance = (rgb) => {
  const [r, g, b] = rgb.map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
/** A colour as painted over `under` (an opaque sRGB triple): alpha blends in gamma space, as browsers do. */
const over = (c, under) => srgb(c).map((v, i) => v * c.a + under[i] * (1 - c.a));
export function contrast(a, b) {
  const [la, lb] = [luminance(a), luminance(b)];
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

// ---------- the block ----------

const value = (v, theme) => (Array.isArray(v) ? v[theme] : v);
/** The dark block has every colour; the light ones only those that differ by theme. */
const decls = (theme, indent) =>
  Object.entries(COLOURS).filter(([, v]) => theme === 0 || Array.isArray(v)).map(([k, v]) => `${indent}--${k}: ${value(v, theme)};`).join("\n");

export function block() {
  const sizes = Object.entries(SIZES).map(([k, v]) => `  --${k}: ${v};`).join("\n");
  return [
    "/* tokens:begin (written by scripts/tokens.mjs from its table, D7; edit the table, then `cargo xtask gen`) */",
    ":root {",
    decls(0, "  "),
    sizes,
    "  color-scheme: dark;",
    "}",
    "@media (prefers-color-scheme: light) {",
    '  :root:not([data-theme="dark"]) {',
    decls(1, "    "),
    "    color-scheme: light;",
    "  }",
    "}",
    ':root[data-theme="light"] {',
    decls(1, "  "),
    "  color-scheme: light;",
    "}",
    "/* tokens:end */",
  ].join("\n");
}

/** Every pair below its ratio, per theme: ["light: faint on well 3.9 < 4.5", …]. */
export function failures() {
  const out = [];
  for (const [theme, name] of [[0, "dark"], [1, "light"]]) {
    const base = srgb(parse(value(COLOURS.bg, theme)));
    const paint = (k, under = base) => {
      const v = COLOURS[k];
      if (!v) throw new Error(`no token --${k}`);
      return over(parse(value(v, theme)), under);
    };
    for (const [fg, bgk, need] of PAIRS) {
      const b = paint(bgk);
      const r = contrast(paint(fg, b), b);
      if (r < need) out.push(`${name}: --${fg} on --${bgk} ${r.toFixed(2)} < ${need}`);
    }
  }
  return out;
}

// The desktop's stylesheet and the phone library's (src/phone, ADR 0024) carry the same block.
const files = ["../src/styles/global.css", "../src/phone/phone.css"].map((f) => fileURLToPath(new URL(f, import.meta.url)));
const RE = /\/\* tokens:begin[\s\S]*?\/\* tokens:end \*\//;

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const check = process.argv.includes("--check");
  const bad = failures();
  if (bad.length) {
    console.error(`tokens: ${bad.length} colour pair(s) below WCAG 2.2 AA:\n  ${bad.join("\n  ")}`);
    process.exit(1);
  }
  for (const css of files) {
    const src = readFileSync(css, "utf8");
    const name = css.slice(css.lastIndexOf("/src/") + 1);
    if (!RE.test(src)) throw new Error(`${name} has no tokens:begin … tokens:end block`);
    const next = src.replace(RE, block());
    if (check) {
      if (next !== src) {
        console.error(`tokens: ${name}'s token block is stale: run \`cargo xtask gen\` (or node scripts/tokens.mjs)`);
        process.exit(1);
      }
    } else if (next !== src) {
      writeFileSync(css, next);
      console.log(`tokens: wrote ${name}`);
    }
  }
  if (check) console.log(`tokens: ${PAIRS.length * 2} colour pairs meet WCAG 2.2 AA in both themes`);
}
