// The phone library in a real browser (opt-in, not part of `cargo xtask check`): the built PWA
// (app/dist-phone: `node node_modules/vite/bin/vite.js build --config vite.phone.config.ts`) served by
// a mock computer with the real server's CSP, driven in headless Chrome over the DevTools protocol at
// iPhone size with touch. Rampset's Playwright end-to-end ideas without Playwright: picks only by
// default, the timeline drawn a screenful at a time, Picks / All remembered, the service worker
// keeping the shell and thumbnails but never the API, select, pinch, back, the loupe, an
// unreachable computer and a revoke. Its own Chrome profile in a temp folder.
//   node scripts/phone-browser-test.mjs [dist-phone dir]
import http from "node:http";
import { readFileSync, existsSync, mkdtempSync, rmSync } from "node:fs";
import { join, extname } from "node:path";
import { tmpdir } from "node:os";
import { spawn } from "node:child_process";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";

const DIST = process.argv[2] ?? fileURLToPath(new URL("../../dist-phone", import.meta.url));
const CHROME = [
  process.env.CHROME,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((p) => p && existsSync(p));
if (!CHROME || !existsSync(join(DIST, "sw.js"))) {
  console.log(`phone-browser-test: skipped (${CHROME ? "no phone build in " + DIST : "no Chrome; set CHROME"})`);
  process.exit(0);
}
const CSP = "default-src 'self'; img-src 'self' blob: data:; media-src 'self' blob:; connect-src 'self'; style-src 'self' 'unsafe-inline'; script-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";
const future = Math.floor(Date.now() / 1000) + 86400;
// 60 days × 40 shots, every 5th a pick, newest first.
const all = [];
for (let d = 0; d < 60; d++) {
  const day = new Date(Date.UTC(2026, 10, 20) - d * 3 * 86400000).toISOString().slice(0, 10);
  for (let i = 0; i < 40; i++) all.push({ day, n: d * 40 + i, pick: i % 5 === 0 });
}
const view = (picks) => (picks ? all.filter((s) => s.pick) : all);
const shot = (s) => ({ id: `p.${s.n}`, name: `DSC${String(s.n).padStart(5, "0")}`, video: false, taken: `${s.day}T10:00:00`, flag: s.pick ? "pick" : null, rating: 0, label: null, edited: false, aspect: 1.5, thumb: `/m/t/p.${s.n}?w=400&d=dev1&x=${future}&s=x`, view: `/m/v/p.${s.n}?d=dev1&x=${future}&s=x`, share: `/m/s/p.${s.n}?d=dev1&x=${future}&s=x`, file: `DSC${s.n}.jpg`, bytes: 0 });
const reqs = [];
let offline = false;
const server = http.createServer((req, res) => {
  const u = new URL(req.url, "http://x");
  reqs.push(u.pathname + u.search);
  const json = (v, st = 200) => { res.writeHead(st, { "content-type": "application/json", "cache-control": "no-store" }); res.end(JSON.stringify(v)); };
  if (offline) { req.socket.destroy(); return; }
  if (u.pathname.startsWith("/api/") && req.headers.authorization !== "Bearer t") return json({ error: "pair" }, 401);
  const picks = u.searchParams.get("picks") === "1";
  if (u.pathname === "/api/me") return json({ device: { id: "dev1", name: "iPhone" }, server: "Shotseer on Test", version: "x", watermarks: 0, can_write: false });
  if (u.pathname === "/api/timeline/days") {
    const days = [];
    for (const s of view(picks)) { const l = days[days.length - 1]; if (l && l[0] === s.day) l[1]++; else days.push([s.day, 1]); }
    return json({ version: picks ? "vp" : "va", days, total: view(picks).length });
  }
  if (u.pathname === "/api/timeline") {
    const v = view(picks);
    let from = 0;
    if (u.searchParams.get("after")) from = Number(u.searchParams.get("after"));
    else if (u.searchParams.get("at")) from = v.findIndex((s) => s.day <= u.searchParams.get("at"));
    const lim = Number(u.searchParams.get("limit") || 120);
    const page = v.slice(from, from + lim);
    return json({ version: picks ? "vp" : "va", shots: page.map(shot), next: from + lim < v.length ? String(from + lim) : null });
  }
  if (u.pathname === "/api/days") return json([{ id: "p.day", name: "2026-11-20 Fiesta", shots: 40, cover: null, videos: false }]);
  if (u.pathname === "/api/day") return json({ name: "2026-11-20 Fiesta", shots: view(picks).slice(0, 40).map(shot) });
  if (u.pathname === "/api/collections") return json([]);
  if (u.pathname.startsWith("/m/")) {
    const n = Number(u.pathname.split(".")[1]);
    res.writeHead(200, { "content-type": "image/svg+xml", "cache-control": "private, max-age=86400" });
    return res.end(`<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="hsl(${n * 7 % 360},60%,50%)"/></svg>`);
  }
  let f = join(DIST, u.pathname === "/" ? "index.html" : u.pathname);
  if (!existsSync(f) || !extname(f)) f = join(DIST, "index.html");
  const ct = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".png": "image/png", ".webmanifest": "application/manifest+json" }[extname(f)] ?? "application/octet-stream";
  res.writeHead(200, { "content-type": ct, "content-security-policy": CSP, "cache-control": f.includes("/assets/") ? "public, max-age=31536000, immutable" : "no-cache" });
  res.end(readFileSync(f));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const ORIGIN = `http://localhost:${server.address().port}`;

const prof = mkdtempSync(join(tmpdir(), "phone-smoke-"));
const chrome = spawn(CHROME, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${prof}`, "--no-first-run", "--no-default-browser-check", "about:blank"], { stdio: "ignore" });
let port;
for (let i = 0; i < 100 && !port; i++) { await new Promise((r) => setTimeout(r, 100)); try { port = readFileSync(join(prof, "DevToolsActivePort"), "utf8").split("\n")[0]; } catch {} }
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const ws = new WebSocket(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0;
const pending = new Map();
const problems = [];
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  if (d.id && pending.has(d.id)) { pending.get(d.id)(d); pending.delete(d.id); }
  if (d.method === "Runtime.exceptionThrown") problems.push("exception: " + JSON.stringify(d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text));
  if (d.method === "Runtime.consoleAPICalled" && ["error", "warning"].includes(d.params.type)) problems.push("console: " + d.params.args.map((a) => a.value ?? a.description).join(" "));
  if (d.method === "Log.entryAdded" && d.params.entry.level === "error" && !/Failed to load resource|ERR_/.test(d.params.entry.text)) problems.push("log: " + d.params.entry.text);
};
const cdp = (method, params = {}) => new Promise((r, j) => { const i = ++id; pending.set(i, (d) => (d.error ? j(new Error(method + ": " + d.error.message)) : r(d.result))); ws.send(JSON.stringify({ id: i, method, params })); });
const js = async (expr) => { const r = await cdp("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(expr + ": " + r.exceptionDetails.exception?.description); return r.result.value; };
const until = async (expr, what, ms = 8000) => { const t = Date.now(); while (Date.now() - t < ms) { if (await js(expr).catch(() => false)) return; await new Promise((r) => setTimeout(r, 100)); } throw new Error("timed out: " + what); };
const click = (sel, text) => js(`(() => { const el = [...document.querySelectorAll(${JSON.stringify(sel)})].find(e => ${text ? `e.textContent.trim() === ${JSON.stringify(text)}` : "true"}); if (!el) throw new Error("no ${sel} ${text ?? ""}"); el.click(); return true; })()`);
const step = (s) => console.log("  ✓ " + s);

try {
  await cdp("Runtime.enable"); await cdp("Log.enable"); await cdp("Page.enable"); await cdp("Network.enable");
  await cdp("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 3, mobile: true });
  await cdp("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 5 });
  await cdp("Page.navigate", { url: ORIGIN + "/" });
  await until(`!!document.querySelector("#code")`, "the pair screen");
  step("unpaired: the pair screen");
  await js(`localStorage.setItem("shotseer.token", "t"); location.reload(); true`);
  await until(`document.querySelectorAll(".tile[data-pos]").length > 8`, "timeline tiles");
  assert.ok(reqs.includes("/api/timeline/days?x=1&picks=1"), "picks only by default: " + reqs.filter((r) => r.includes("timeline")));
  assert.equal(await js(`document.querySelector('.filter button[aria-pressed="true"]').textContent`), "Picks");
  const n = await js(`document.querySelectorAll(".tile").length`);
  assert.ok(n > 0 && n <= 120, "only picks, virtualised: " + n);
  step(`opens on the timeline, picks only (${n} tiles drawn of 480 picks), the server filters`);
  assert.equal(await js(`document.querySelector(".sticky")?.textContent`), "Fri 20 Nov 2026");
  step("sticky day header");
  // Scroll far down: later shots come in by day or cursor.
  reqs.length = 0;
  await js(`scrollTo(0, document.documentElement.scrollHeight * 0.85); true`);
  await until(`Math.max(...[...document.querySelectorAll(".tile[data-pos]")].map(e => +e.dataset.pos)) > 380`, "tiles far down");
  assert.ok(reqs.some((r) => r.startsWith("/api/timeline?") && /at=|after=/.test(r)), reqs.join(" "));
  const drawn = await js(`document.querySelectorAll(".tile").length`);
  assert.ok(drawn < 150, "virtualised: " + drawn);
  step(`scrolled 85% down: pages fetched as they come into view (${reqs.filter((r) => r.startsWith("/api/timeline?")).length} requests), ${drawn} tiles drawn`);
  // The scrubber exists and is a slider.
  assert.ok(await js(`!!document.querySelector('[role="slider"][aria-label="Jump to a month"]')`));
  const vt = await js(`document.querySelector('[role="slider"]').getAttribute("aria-valuetext")`);
  assert.match(vt, /20\d\d$/);
  step("month scrubber: " + vt);
  // All: lay out again without the filter, and remember it for this paired phone.
  await click(".filter button", "All");
  await until(`[...document.querySelectorAll(".tile[data-pos]")].length > 8 && !!document.querySelector('.filter button[aria-pressed="true"]') && document.querySelector('.filter button[aria-pressed="true"]').textContent === "All"`, "all");
  assert.ok(reqs.includes("/api/timeline/days?x=1"));
  assert.equal(await js(`localStorage.getItem("shotseer.picks.dev1")`), "all");
  await js(`location.reload(); true`);
  await until(`document.querySelectorAll(".tile[data-pos]").length > 8`, "tiles after reload");
  assert.equal(await js(`document.querySelector('.filter button[aria-pressed="true"]').textContent`), "All");
  step("Picks / All switch, remembered per paired phone across a reload");
  // Service worker in charge, shell cached, no API cached.
  await until(`!!navigator.serviceWorker.controller`, "sw controls");
  const keys = await js(`(async () => { const out = []; for (const n of await caches.keys()) for (const r of await (await caches.open(n)).keys()) out.push(n + " " + new URL(r.url).pathname); return out; })()`);
  assert.ok(keys.some((k) => k.startsWith("shotseer-shell-") && k.endsWith(" /")), keys.slice(0, 5).join(","));
  assert.ok(keys.some((k) => k.startsWith("shotseer-thumbs-v2 /m/t/")), "thumbnails kept");
  assert.ok(!keys.some((k) => k.includes("/api/") || /\/m\/[svc]\//.test(k)));
  step(`service worker controls the page; ${keys.length} kept: shell + thumbnails, never the API`);
  // Select across the timeline.
  await click(".bar button", "Select");
  await js(`[...document.querySelectorAll(".tile[data-pos]")].slice(0, 3).forEach(e => e.click()); true`);
  assert.match(await js(`document.querySelector(".dock span").textContent`), /^3 of at most 10/);
  await click(".bar button", "Done");
  step("select mode: three picked, Share dock");
  // Pinch: two fingers spread → fewer columns.
  const before = await js(`getComputedStyle(document.querySelector(".row")).gridTemplateColumns.split(" ").length`);
  const pt = (x, y, id) => ({ x, y, id, radiusX: 1, radiusY: 1, force: 1 });
  await cdp("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [pt(150, 400, 1), pt(240, 400, 2)] });
  for (let s = 1; s <= 6; s++) await cdp("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [pt(150 - s * 15, 400, 1), pt(240 + s * 15, 400, 2)] });
  await cdp("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await new Promise((r) => setTimeout(r, 300));
  const after = await js(`getComputedStyle(document.querySelector(".row")).gridTemplateColumns.split(" ").length`);
  assert.ok(after < before, `pinch: ${before} → ${after} columns`);
  step(`pinch out: ${before} → ${after} columns`);
  // Days tab, a day, back (scroll restored for the timeline).
  const y0 = await js(`scrollY`);
  await click(".tabs button", "Days");
  await until(`!!document.querySelector("button.day")`, "days list");
  await click("button.day");
  await until(`document.querySelectorAll(".grid .tile").length > 0`, "the day's grid");
  await js(`history.back(); true`);
  await until(`!!document.querySelector("button.day")`, "back to days");
  await click(".tabs button", "Library");
  await new Promise((r) => setTimeout(r, 200));
  assert.equal(Math.round(await js(`scrollY`)), Math.round(y0), "the timeline's place is kept");
  step("Days › a day › back › Library: the timeline's place kept");
  // Loupe from the timeline.
  await js(`document.querySelector(".tile[data-pos]").click(); true`);
  await until(`!!document.querySelector(".loupe")`, "loupe");
  await js(`history.back(); true`);
  await until(`!document.querySelector(".loupe")`, "loupe closed");
  step("loupe opens from the timeline and closes with back");
  // Offline launch: the kept shell, saying it can't reach the computer.
  offline = true;
  await js(`location.reload(); true`);
  await until(`!!document.querySelector(".error")`, "offline message", 12000);
  assert.match(await js(`document.querySelector(".error").textContent`), /Can't reach the computer/);
  step("computer unreachable: the app still opens from the phone and says so");
  // Revoked: a 401 drops the kept thumbnails and shows pairing.
  offline = false;
  await js(`localStorage.setItem("shotseer.token", "revoked"); location.reload(); true`);
  await until(`!!document.querySelector("#code")`, "pair screen after revoke");
  await until(`(async () => !(await caches.keys()).some(k => k.startsWith("shotseer-thumbs")))()`, "thumbs dropped");
  step("revoked: pairing screen, kept thumbnails dropped");
  const real = problems.filter((p) => !/Failed to fetch|ERR_|net::/.test(p));
  assert.deepEqual(real, [], "no errors, CSP violations or exceptions");
  step("no console errors, exceptions or CSP violations");
  console.log("phone-browser-test: OK");
} catch (e) {
  console.log("FAILED:", e.message, "\nproblems:", problems.slice(0, 10));
  process.exitCode = 1;
} finally {
  ws.close(); chrome.kill(); server.close();
  setTimeout(() => rmSync(prof, { recursive: true, force: true }), 500);
}
