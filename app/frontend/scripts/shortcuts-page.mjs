// Writes site/shortcuts.html from the app's shortcut table (src/lib/keys.ts), so the website lists
// exactly the keys the app has. `--check` fails instead when the committed page is out of date.
// Run by `cargo xtask shortcuts` (write) and `cargo xtask check` (check).
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const src = readFileSync(here("../src/lib/keys.ts"), "utf8");
const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
const { SHORTCUTS, SCOPES, keysOf } = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const kbd = (keys) => keys.map((k) => `<kbd>${esc(k)}</kbd>`).join(" ");

const sections = SCOPES.map((sc) => {
  const rows = SHORTCUTS.filter((s) => s.scope === sc.id)
    .map((s) => `      <tr><td>${esc(s.label)}</td><td>${kbd(keysOf(s, false))}</td><td>${kbd(keysOf(s, true))}</td></tr>`)
    .join("\n");
  return `  <section class="keys-group">
    <h2>${esc(sc.title)}</h2>${sc.note ? `\n    <p class="muted">${esc(sc.note)}</p>` : ""}
    <table class="keys-table">
      <thead><tr><th>Action</th><th>Windows &amp; Linux</th><th>macOS</th></tr></thead>
      <tbody>
${rows}
      </tbody>
    </table>
  </section>`;
}).join("\n\n");

const page = `<!doctype html>
<!-- Generated from app/frontend/src/lib/keys.ts by app/frontend/scripts/shortcuts-page.mjs (cargo xtask shortcuts). Don't edit. -->
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Siftshot keyboard shortcuts</title>
<meta name="description" content="Every keyboard shortcut in Siftshot: Lightroom Classic's keys for flags, stars, colour labels, the loupe and develop.">
<meta name="theme-color" content="#0b0b0d">
<link rel="icon" href="img/favicon.png">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Inter+Tight:wght@500;600;700;800&family=Inter:wght@400;500;600&family=JetBrains+Mono:wght@400;500&display=swap" rel="stylesheet">
<link rel="stylesheet" href="style.css">
</head>
<body>

<header class="nav">
  <a class="brand" href="index.html"><img src="img/icon.png" alt="" width="28" height="28">Siftshot</a>
  <nav>
    <a href="index.html#cull">Cull</a>
    <a href="index.html#develop">Develop</a>
    <a href="shortcuts.html">Shortcuts</a>
  </nav>
</header>

<main class="keys-page">
  <div class="section-head">
    <p class="kicker">Keyboard</p>
    <h1>Lightroom's keys, <span class="grad">where Siftshot has the feature.</span></h1>
    <p>Flags, stars, colour labels, the loupe and develop use Lightroom Classic's defaults, so your hands already know them.
      In the app, <kbd>Ctrl</kbd> <kbd>/</kbd> (<kbd>⌘/</kbd> on a Mac) shows this list.</p>
  </div>

${sections}
</main>

<footer class="foot">
  <div><img src="img/icon.png" alt="" width="20" height="20"> Siftshot · MIT</div>
  <div class="muted">Generated from the app's own shortcut table.</div>
</footer>
</body>
</html>
`;

const out = here("../../../site/shortcuts.html");
if (process.argv.includes("--check")) {
  let old = "";
  try { old = readFileSync(out, "utf8"); } catch {}
  if (old !== page) {
    console.error("site/shortcuts.html is out of date with app/frontend/src/lib/keys.ts: run `cargo xtask shortcuts`");
    process.exit(1);
  }
} else {
  writeFileSync(out, page);
  console.log(`wrote ${out}`);
}
