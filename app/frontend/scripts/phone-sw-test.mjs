// The phone library's service worker (src/phone/public/sw.js) run for real in Node, against a fake
// Cache Storage and a network that can be online, offline, hung, flappy or failing (the tunnel's
// 502): Rampset's lifecycle, security and network end-to-end ideas, without a browser. Also the
// build steps that stamp it (scripts/phone-build.mjs). Run from phone-test.mjs.
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { finish, solidPng, splashLinks, SPLASH, stamp } from "./phone-build.mjs";

const SW = readFileSync(fileURLToPath(new URL("../src/phone/public/sw.js", import.meta.url)), "utf8");
const ORIGIN = "https://k3j9x2qa.siftshot.example.com:47822";
const DAY = 86_400;
const future = Math.floor(Date.now() / 1000) + DAY;
const past = Math.floor(Date.now() / 1000) - 60;

// ---------- the build steps ----------

{
  const png = solidPng(3, 2, [1, 2, 3]);
  assert.deepEqual([...png.subarray(1, 4)], [0x50, 0x4e, 0x47]);
  assert.equal(png.readUInt32BE(16), 3);
  assert.equal(png.readUInt32BE(20), 2);
  assert.ok(solidPng(1320, 2868, [26, 27, 29]).length < 64 << 10, "a launch screen is small: it's embedded in the app");
  assert.equal((splashLinks().match(/apple-touch-startup-image/g) ?? []).length, SPLASH.length);

  const dir = mkdtempSync(join(tmpdir(), "siftshot-phone-build-"));
  try {
    mkdirSync(join(dir, "assets"));
    writeFileSync(join(dir, "index.html"), "<!doctype html>");
    writeFileSync(join(dir, "assets", "index-abc.js"), "1");
    writeFileSync(join(dir, "manifest.webmanifest"), "{}");
    writeFileSync(join(dir, "sw.js"), SW);
    const a = finish(dir);
    const sw = readFileSync(join(dir, "sw.js"), "utf8");
    assert.ok(sw.includes(`const VERSION = "${a.version}";`));
    assert.ok(a.precache.includes("/") && !a.precache.includes("/index.html"), "the page is kept as /");
    assert.ok(a.precache.includes("/assets/index-abc.js"));
    assert.ok(a.precache.includes("/splash-1179x2556.png"));
    assert.ok(!a.precache.includes("/sw.js"), "the worker never caches itself");
    writeFileSync(join(dir, "assets", "index-abc.js"), "2");
    writeFileSync(join(dir, "sw.js"), SW);
    assert.notEqual(finish(dir).version, a.version, "new files: a new version, so a new worker and cache");
    assert.throws(() => stamp("self.x = 1;", "v", []), /nothing|no VERSION/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// ---------- a fake browser for the worker ----------

class FakeCache {
  map = new Map();
  constructor(net) {
    this.net = net;
  }
  key(r) {
    return new URL(typeof r === "string" ? r : r.url, ORIGIN).href;
  }
  async match(r) {
    return this.map.get(this.key(r))?.clone();
  }
  async put(r, res) {
    this.map.set(this.key(r), res);
  }
  async addAll(list) {
    const got = await Promise.all(list.map((u) => this.net.fetch(new Request(new URL(u, ORIGIN)))));
    if (got.some((r) => !r.ok)) throw new TypeError("addAll: a request failed");
    list.forEach((u, i) => this.map.set(this.key(u), got[i]));
  }
  async delete(r) {
    return this.map.delete(this.key(r));
  }
  async keys() {
    return [...this.map.keys()].map((u) => new Request(u));
  }
}

class FakeCaches {
  names = new Map();
  constructor(net) {
    this.net = net;
  }
  async open(n) {
    if (!this.names.has(n)) this.names.set(n, new FakeCache(this.net));
    return this.names.get(n);
  }
  async keys() {
    return [...this.names.keys()];
  }
  async delete(n) {
    return this.names.delete(n);
  }
  async match(r, o = {}) {
    for (const [n, c] of this.names) {
      if (o.cacheName && n !== o.cacheName) continue;
      const hit = await c.match(r);
      if (hit) return hit;
    }
    return undefined;
  }
  /** Every kept address, as paths with their query. */
  all() {
    return [...this.names.values()].flatMap((c) => [...c.map.keys()].map((u) => new URL(u).pathname + new URL(u).search));
  }
}

/** The computer: a page, its files, the API, pictures. Counts what reached it. */
function computer(net) {
  const hits = [];
  net.serve = (req) => {
    const u = new URL(req.url);
    hits.push(u.pathname);
    const res = (status, body, type, cc = "no-cache") => {
      const r = new Response(body, { status, headers: { "content-type": type, "cache-control": cc } });
      Object.defineProperty(r, "type", { value: "basic" });
      return r;
    };
    if (net.status) return res(net.status, "<h1>Bad gateway</h1>", "text/html");
    if (u.pathname === "/" || u.pathname === "/pair") return res(200, `<!doctype html>page ${net.build}`, "text/html; charset=utf-8");
    if (u.pathname.startsWith("/assets/") || /\.(png|webmanifest)$/.test(u.pathname)) {
      return net.missing?.includes(u.pathname) ? res(404, "{}", "application/json") : res(200, `file ${u.pathname}`, "text/javascript");
    }
    if (u.pathname.startsWith("/api/")) return res(200, `{"you":"${req.headers.get("authorization")}"}`, "application/json", "no-store");
    if (u.pathname.startsWith("/m/")) {
      if (Number(u.searchParams.get("x")) * 1000 < Date.now()) return res(403, '{"error":"expired"}', "application/json", "no-store");
      if (u.searchParams.get("nostore")) return res(200, "jpeg", "image/jpeg", "no-store");
      return res(200, `jpeg ${u.pathname}`, "image/jpeg", "private, max-age=86400");
    }
    return res(404, "{}", "application/json");
  };
  return hits;
}

function network() {
  const net = { mode: "online", build: 1, status: 0, missing: null, serve: null };
  net.fetch = (req) => {
    const mode = net.mode === "flappy" ? (net.flap = !net.flap) ? "offline" : "online" : net.mode;
    if (mode === "offline") return Promise.reject(new TypeError("Failed to fetch"));
    if (mode === "hang") return new Promise(() => {});
    return Promise.resolve(net.serve(req));
  };
  return net;
}

/** Load sw.js as a stamped build would be, into a fresh worker global. */
function worker(net, caches, { version = "v1", precache = ["/", "/assets/index-abc.js"], max } = {}) {
  let src = stamp(SW, version, precache).replace("NETWORK_TIMEOUT_MS = 4000", "NETWORK_TIMEOUT_MS = 60");
  if (max) src = src.replace("THUMBS_MAX = 1500", `THUMBS_MAX = ${max}`);
  const listeners = {};
  const state = { skipped: false, claimed: false, preload: false };
  const self = {
    location: new URL(ORIGIN),
    addEventListener: (t, f) => (listeners[t] ??= []).push(f),
    skipWaiting: async () => void (state.skipped = true),
    clients: { claim: async () => void (state.claimed = true) },
    registration: { navigationPreload: { enable: async () => void (state.preload = true) } },
  };
  new Function("self", "caches", "fetch", src)(self, caches, net.fetch);
  const fire = (type, init = {}) => {
    const ev = {
      ...init,
      waits: [],
      waitUntil(p) {
        this.waits.push(Promise.resolve(p));
      },
      respondWith(p) {
        this.response = Promise.resolve(p);
      },
    };
    for (const f of listeners[type] ?? []) f(ev);
    return ev;
  };
  const lifecycle = async (type) => {
    const ev = fire(type);
    await Promise.all(ev.waits);
  };
  /** A request from the page: the worker's answer, or "network" when it stays out of the way. */
  const get = async (path, { navigate = false, preload, headers } = {}) => {
    const request = new Request(new URL(path, ORIGIN), { headers });
    Object.defineProperty(request, "mode", { value: navigate ? "navigate" : "no-cors" });
    const ev = fire("fetch", { request, preloadResponse: Promise.resolve(preload) });
    if (!ev.response) return "network";
    const res = await ev.response;
    // Let its background work (keeping a copy) finish; a hung fetch never does, so don't wait forever.
    await Promise.race([Promise.allSettled(ev.waits), new Promise((r) => setTimeout(r, 200))]);
    return res;
  };
  return { state, lifecycle, get, fire };
}

const text = async (r) => (r === "network" ? r : await r.text());

// ---------- lifecycle: install, take over, clean up ----------

{
  const net = network();
  const hits = computer(net);
  const caches = new FakeCaches(net);
  (await caches.open("siftshot-shell-old")).put("/", new Response("old"));
  (await caches.open("siftshot-thumbs-v2")).put(`/m/t/p.a?d=x&x=${future}&s=1`, new Response("kept"));
  (await caches.open("someone-elses")).put("/", new Response("not ours"));
  const w = worker(net, caches);
  await w.lifecycle("install");
  assert.ok(caches.names.has("siftshot-shell-v1"));
  assert.ok((await caches.match("/assets/index-abc.js", { cacheName: "siftshot-shell-v1" })) !== undefined, "the build's files kept at install");
  assert.ok(hits.includes("/icon-192.png"), "the icons too");
  assert.ok(w.state.skipped, "a new build takes over at once (the page offers the reload)");
  await w.lifecycle("activate");
  assert.deepEqual((await caches.keys()).sort(), ["siftshot-shell-v1", "siftshot-thumbs-v2", "someone-elses"]);
  assert.ok(w.state.claimed && w.state.preload);

  // A shell that can't be kept whole fails the install: the working worker stays in charge.
  const net2 = network();
  computer(net2);
  net2.missing = ["/assets/index-abc.js"];
  const w2 = worker(net2, new FakeCaches(net2));
  await assert.rejects(w2.lifecycle("install"));
  assert.equal(w2.state.skipped, false);
}

// ---------- security: the API and shared files never touch a cache ----------

{
  const net = network();
  const hits = computer(net);
  const caches = new FakeCaches(net);
  const w = worker(net, caches);
  await w.lifecycle("install");
  await w.lifecycle("activate");
  for (const p of ["/api/me", "/api/timeline?picks=1", "/api/pair", `/m/s/p.a?d=x&x=${future}&s=1&size=full`, `/m/v/p.a?d=x&x=${future}&s=1`, `/m/c/v.a?d=x&x=${future}&s=1`]) {
    assert.equal(await w.get(p, { headers: { authorization: "Bearer secret" } }), "network", `${p} goes to the computer untouched`);
  }
  // Even opened as a page (a link to the API), it's never kept as the shell.
  const opened = await w.get("/api/me", { navigate: true });
  assert.equal(opened, "network");
  assert.deepEqual(caches.all().filter((k) => k.startsWith("/api/") || /^\/m\/[svc]\//.test(k)), []);
  assert.ok(!JSON.stringify([...caches.names.values()].map((c) => [...c.map.keys()])).includes("secret"));
  // Other origins and writes: not the worker's business.
  assert.equal(await w.get("https://evil.example/x"), "network");
  assert.ok(hits.length > 0);
}

// ---------- thumbnails: kept, only until their date, only while paired ----------

{
  const net = network();
  const hits = computer(net);
  const caches = new FakeCaches(net);
  const w = worker(net, caches, { max: 3 });
  const t = (n, x = future) => `/m/t/p.${n}?w=400&d=dev&x=${x}&s=sig`;
  assert.equal(await text(await w.get(t("a"))), "jpeg /m/t/p.a");
  const before = hits.length;
  net.mode = "offline";
  assert.equal(await text(await w.get(t("a"))), "jpeg /m/t/p.a", "seen before: shown offline");
  assert.equal(hits.length, before);
  net.mode = "online";
  // Past its signed date a kept copy is never shown, and the computer's 403 is never kept.
  const kept = await caches.open("siftshot-thumbs-v2");
  await kept.put(t("old", past), new Response("stale"));
  const r = await w.get(t("old", past));
  assert.equal(r.status, 403);
  assert.ok(!caches.all().some((k) => k.includes("p.old") && (kept.map.get(new URL(k, ORIGIN).href) ?? {}).status === 403));
  // A no-store answer is never kept.
  await w.get(`${t("n")}&nostore=1`);
  assert.ok(!caches.all().some((k) => k.includes("nostore")));
  // At most THUMBS_MAX, newest kept; the expired one swept too.
  for (const n of ["b", "c", "d", "e"]) await w.get(t(n));
  const left = caches.all().filter((k) => k.startsWith("/m/t/"));
  assert.ok(left.length <= 3, `${left}`);
  assert.ok(left.some((k) => k.includes("p.e")) && !left.some((k) => k.includes("p.old")));
  // Forgetting the pairing (revoked: the page's api.dropKept, or this message) drops them all.
  const ev = w.fire("message", { data: { type: "forget" } });
  await Promise.all(ev.waits);
  assert.deepEqual(caches.all().filter((k) => k.startsWith("/m/t/")), []);
}

// ---------- the network a phone has: offline, hung, the tunnel down, flappy ----------

{
  const net = network();
  const hits = computer(net);
  const caches = new FakeCaches(net);
  const w = worker(net, caches);
  await w.lifecycle("install");
  await w.lifecycle("activate");
  // Online: the network's page, kept for next time (a new build lands).
  net.build = 2;
  assert.equal(await text(await w.get("/", { navigate: true })), "<!doctype html>page 2");
  assert.equal(await text(await caches.match("/", { cacheName: "siftshot-shell-v1" })), "<!doctype html>page 2");
  // Any route of the app is the same page.
  assert.equal(await text(await w.get("/pair", { navigate: true })), "<!doctype html>page 2");
  // Offline: the kept page (it says the computer can't be reached).
  net.mode = "offline";
  assert.equal(await text(await w.get("/", { navigate: true })), "<!doctype html>page 2");
  assert.equal(await text(await w.get("/assets/index-abc.js")), "file /assets/index-abc.js", "the app's files from the phone");
  // Hung (a LAN address for a computer that's asleep): the kept page after the timeout, not a spinner.
  net.mode = "hang";
  const t0 = Date.now();
  assert.equal(await text(await w.get("/", { navigate: true })), "<!doctype html>page 2");
  assert.ok(Date.now() - t0 < 1000);
  // The tunnel down: Cloudflare's 502 is never shown or kept; the kept page is.
  net.mode = "online";
  net.status = 502;
  assert.equal(await text(await w.get("/", { navigate: true })), "<!doctype html>page 2");
  assert.equal(await text(await caches.match("/", { cacheName: "siftshot-shell-v1" })), "<!doctype html>page 2");
  net.status = 0;
  // Flappy: every launch gets a page.
  net.mode = "flappy";
  for (let i = 0; i < 8; i++) assert.equal((await w.get("/", { navigate: true })).status, 200, `flappy launch ${i}`);
  // The worker's navigation preload answer is used when there is one.
  net.mode = "online";
  const n = hits.length;
  const pre = new Response("<!doctype html>preloaded", { headers: { "content-type": "text/html" } });
  assert.equal(await text(await w.get("/", { navigate: true, preload: pre })), "<!doctype html>preloaded");
  assert.equal(hits.length, n);
  // Never online, nothing kept: the browser's own error, not a made-up page.
  const fresh = new FakeCaches(net);
  net.mode = "offline";
  const w3 = worker(net, fresh);
  assert.equal((await w3.get("/", { navigate: true })).type, "error");
}

console.log("phone-sw-test: the worker installs, takes over, keeps only the shell and dated thumbnails, and opens offline, hung, flappy and with the tunnel down");
