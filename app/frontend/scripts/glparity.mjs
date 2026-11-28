// Render an edit through the real WebGL preview (lib/gldevelop.ts in headless Chrome) and compare it
// with the Rust renderer's output for the same edit (examples/dustparity.rs writes the inputs):
//   cargo run --release --example dustparity -- <dir>      # src.png, edit.json, rust.png per case
//   node app/frontend/scripts/glparity.mjs <dir>           # → prints and writes <dir>/parity.json
// Needs Chrome/Chromium/Edge (CHROME=<path> to choose). Exit code 1 when a case is over its limits.
import { readFileSync, writeFileSync, readdirSync, existsSync, mkdtempSync } from "node:fs";
import { join, dirname } from "node:path";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const lib = join(here, "../src/lib");
const ts = (await import(join(here, "../node_modules/typescript/lib/typescript.js"))).default;
const js = (f) => ts.transpileModule(readFileSync(join(lib, f), "utf8"), { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
const dataUrl = (mime, s) => `data:${mime};base64,${Buffer.from(s).toString("base64")}`;
const gldust = dataUrl("text/javascript", js("gldust.ts"));
const gldevelop = dataUrl("text/javascript", js("gldevelop.ts").replace(/from\s+["']\.\/gldust["']/, `from "${gldust}"`));

const dir = process.argv[2];
if (!dir) { console.error("usage: glparity.mjs <dir from examples/dustparity>"); process.exit(2); }
const cases = readdirSync(dir).filter((d) => existsSync(join(dir, d, "edit.json"))).sort();
const chrome = process.env.CHROME ?? ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "/usr/bin/chromium", "/usr/bin/google-chrome"].find(existsSync);
if (!chrome) { console.error("no Chrome/Edge found (set CHROME)"); process.exit(2); }

let failed = false;
const results = {};
for (const c of cases) {
  const d = join(dir, c);
  const edit = readFileSync(join(d, "edit.json"), "utf8");
  const meta = JSON.parse(readFileSync(join(d, "case.json"), "utf8"));
  const png = (f) => "data:image/png;base64," + readFileSync(join(d, f)).toString("base64");
  const page = `<!doctype html><canvas id=c></canvas><pre id=out>pending</pre><script type=module>
import { GlDevelop } from "${gldevelop}";
const load = (u) => new Promise((ok, no) => { const i = new Image(); i.onload = () => ok(i); i.onerror = no; i.src = u; });
try {
  const [src, rust] = await Promise.all([load("${png("src.png")}"), load("${png("rust.png")}")]);
  const cv = document.getElementById("c"), g = new GlDevelop(cv);
  g.orientation = ${meta.orientation};
  g.setImage(src); g.render(${edit}, true);
  const w = cv.width, h = cv.height;
  const k = document.createElement("canvas"); k.width = w; k.height = h;
  const x = k.getContext("2d"); x.drawImage(cv, 0, 0); const a = x.getImageData(0, 0, w, h).data;
  x.clearRect(0, 0, w, h); x.drawImage(rust, 0, 0); const b = x.getImageData(0, 0, w, h).data;
  let sum = 0, max = 0, over2 = 0, sSum = 0, sMax = 0, sN = 0;
  const spots = ${JSON.stringify(meta.spots_px)};
  for (let y = 0; y < h; y++) for (let xx = 0; xx < w; xx++) {
    const i = (y * w + xx) * 4;
    const inSpot = spots.some(([sx, sy, r]) => Math.hypot(xx + 0.5 - sx, y + 0.5 - sy) < r);
    for (let c = 0; c < 3; c++) {
      const e = Math.abs(a[i + c] - b[i + c]);
      sum += e; max = Math.max(max, e); if (e > 2) over2++;
      if (inSpot) { sSum += e; sMax = Math.max(sMax, e); sN++; }
    }
  }
  document.getElementById("out").textContent = JSON.stringify({ size: [w, h], rust: [rust.naturalWidth, rust.naturalHeight], mean: sum / (w * h * 3), max, over2: over2 / (w * h * 3), spotMean: sSum / Math.max(1, sN), spotMax: sMax, spotPx: sN / 3 });
} catch (e) { document.getElementById("out").textContent = JSON.stringify({ error: String(e) }); }
</script>`;
  const tmp = mkdtempSync(join(tmpdir(), "glparity-"));
  const f = join(tmp, "page.html");
  writeFileSync(f, page);
  // Chrome can exit non-zero after a clean --dump-dom (GPU process noise): read what it printed.
  const dom = spawnSync(chrome, ["--headless=new", "--disable-gpu-sandbox", "--use-angle=" + (process.platform === "darwin" ? "metal" : "default"), "--enable-unsafe-swiftshader",
    "--virtual-time-budget=20000", "--dump-dom", "file://" + f], { encoding: "utf8", maxBuffer: 64 << 20, stdio: ["ignore", "pipe", "ignore"] }).stdout ?? "";
  const m = dom.match(/<pre id="out">([^<]*)<\/pre>/);
  if (!m) { console.log(`FAIL ${c}: no result from Chrome`); failed = true; continue; }
  const r = JSON.parse(m[1].replace(/&quot;/g, '"'));
  const ok = !r.error && r.size[0] === r.rust[0] && r.size[1] === r.rust[1] && r.mean < meta.limits.mean && r.spotMax <= meta.limits.spotMax && r.spotMean < meta.limits.spotMean;
  results[c] = { ...r, limits: meta.limits, ok };
  console.log(`${ok ? "ok  " : "FAIL"} ${c}: ${JSON.stringify(r)}`);
  failed ||= !ok;
}
writeFileSync(join(dir, "parity.json"), JSON.stringify(results, null, 1));
process.exit(failed ? 1 : 0);
