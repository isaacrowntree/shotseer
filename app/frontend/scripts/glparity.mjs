// Render edits through the Edit view's real GPU preview (lib/gpu/develop.ts, in headless Chrome) on each
// backend and compare with the Rust renderer's output for the same edit (examples/gpuparity.rs writes
// the inputs: every tool the preview draws):
//   cargo run --release --example gpuparity -- <dir>     # src.png, edit.json, case.json, rust.png per case
//   node app/frontend/scripts/glparity.mjs <dir> [--backend=webgl|webgpu|all] [--hdr]   # → <dir>/parity.json
//   (--hdr, WebGPU: the HDR path on with a plane of no gain, which must still show the SDR picture)
// `all` (the default) runs WebGL2, then WebGPU when headless Chrome gives an adapter (said when it
// doesn't). Needs Chrome/Chromium/Edge (CHROME=<path> to choose). Exit code 1 when a case is over its limits.
import { readFileSync, writeFileSync, readdirSync, existsSync, mkdtempSync } from "node:fs";
import { join, dirname } from "node:path";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const args = process.argv.slice(2);
const dir = args.find((a) => !a.startsWith("--"));
const opt = (k, d) => args.find((a) => a.startsWith(`--${k}=`))?.slice(k.length + 3) ?? d;
if (!dir) { console.error("usage: glparity.mjs <dir from examples/gpuparity> [--backend=webgl|webgpu|all]"); process.exit(2); }
const which = opt("backend", "all");

// The runtime as the app ships it, bundled into one module (Vite, as `cargo xtask ui` builds it).
const { build } = await import(join(root, "node_modules/vite/dist/node/index.js"));
const out = mkdtempSync(join(tmpdir(), "glparity-build-"));
await build({
  configFile: false, root, logLevel: "error",
  build: { outDir: out, emptyOutDir: true, minify: false, lib: { entry: opt("entry", join(root, "src/lib/gpu/develop.ts")), formats: ["es"], fileName: "develop" } },
});
const bundle = `data:text/javascript;base64,${readFileSync(join(out, "develop.js")).toString("base64")}`;

const hdr = process.argv.includes("--hdr");
const cases = readdirSync(dir).filter((d) => existsSync(join(dir, d, "edit.json"))).sort();
const chrome = process.env.CHROME ?? ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "/usr/bin/chromium", "/usr/bin/google-chrome"].find(existsSync);
if (!chrome) { console.error("no Chrome/Edge found (set CHROME)"); process.exit(2); }

function run(page) {
  const tmp = mkdtempSync(join(tmpdir(), "glparity-"));
  const f = join(tmp, "page.html");
  writeFileSync(f, page);
  // Chrome can exit non-zero after a clean --dump-dom (GPU process noise): read what it printed.
  const flags = ["--headless=new", "--disable-gpu-sandbox", "--enable-unsafe-webgpu", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist",
    "--use-angle=" + (process.platform === "darwin" ? "metal" : "default"), "--enable-features=Vulkan,WebGPU",
    "--virtual-time-budget=30000", "--dump-dom", "file://" + f];
  const dom = spawnSync(chrome, flags, { encoding: "utf8", maxBuffer: 64 << 20, stdio: ["ignore", "pipe", "ignore"] }).stdout ?? "";
  const m = dom.match(/<pre id="out">([^<]*)<\/pre>/);
  return m ? JSON.parse(m[1].replace(/&quot;/g, '"').replace(/&amp;/g, "&")) : { error: "no result from Chrome" };
}

let failed = false;
const results = {};
const backends = which === "all" ? ["webgl", "webgpu"] : [which];
for (const backend of backends) {
  for (const c of cases) {
    const d = join(dir, c);
    const edit = readFileSync(join(d, "edit.json"), "utf8");
    const meta = JSON.parse(readFileSync(join(d, "case.json"), "utf8"));
    const png = (f) => "data:image/png;base64," + readFileSync(join(d, f)).toString("base64");
    const page = `<!doctype html><canvas id=c></canvas><pre id=out>pending</pre><script type=module>
import { createDevelop } from "${bundle}";
const load = (u) => new Promise((ok, no) => { const i = new Image(); i.onload = () => ok(i); i.onerror = no; i.src = u; });
try {
  const [src, rust] = await Promise.all([load("${png("src.png")}"), load("${png("rust.png")}")]);
  const cv = document.getElementById("c");
  const g = await createDevelop(cv, { backends: ["${backend}"] });
  if (!g) throw new Error("unavailable");
  g.orientation = ${meta.orientation};
  g.setImage(src); g.setLens(${JSON.stringify(meta.lens ?? null)}); g.setMatte(${JSON.stringify(meta.matte ?? null)}); g.setSkin(${JSON.stringify(meta.skin ?? null)});
  if (${hdr}) {
    // HDR smoke (--hdr, WebGPU): a gain plane with no gain but one bright corner turns the HDR path
    // on; where the gain is 1 the extended canvas must show the SDR picture.
    const p = document.createElement("canvas"); p.width = src.naturalWidth; p.height = src.naturalHeight;
    const px = p.getContext("2d"); px.fillStyle = "#000"; px.fillRect(0, 0, p.width, p.height); px.fillStyle = "#fff"; px.fillRect(0, 0, 1, 1);
    g.headroom = 4; g.hdrOn = true; g.setGain(await load(p.toDataURL()));
    if (!g.hdrAvailable) throw new Error("HDR not available");
  }
  g.render(${edit}, true);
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
  document.getElementById("out").textContent = JSON.stringify({ backend: g.backend, size: [w, h], rust: [rust.naturalWidth, rust.naturalHeight], mean: +(sum / (w * h * 3)).toFixed(3), max, over2: +(over2 / (w * h * 3)).toFixed(4), spotMean: +(sSum / Math.max(1, sN)).toFixed(3), spotMax: sMax, spotPx: sN / 3 });
} catch (e) { document.getElementById("out").textContent = JSON.stringify({ error: String(e) }); }
</script>`;
    const r = run(page);
    if (r.error === "Error: unavailable" && backend === "webgpu") {
      console.log(`skip webgpu: headless Chrome gave no WebGPU adapter here`);
      break;
    }
    const ok = !r.error && r.size[0] === r.rust[0] && r.size[1] === r.rust[1] && r.mean < meta.limits.mean && r.spotMax <= meta.limits.spotMax && r.spotMean < meta.limits.spotMean;
    (results[backend] ??= {})[c] = { ...r, limits: meta.limits, ok };
    console.log(`${ok ? "ok  " : "FAIL"} ${backend} ${c}: ${JSON.stringify(r)}`);
    failed ||= !ok;
  }
}
writeFileSync(join(dir, "parity.json"), JSON.stringify(results, null, 1));
process.exit(failed ? 1 : 0);
