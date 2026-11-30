// Siftshot phone library's service worker (ADR 0025; ideas from Rampset's, docs/research/pwa-from-rampset.md).
//
// - The app's shell (its page, scripts, styles, icons, launch screens) is cached whole at install,
//   in a cache named after the build (`VERSION`, stamped by vite.phone.config.ts with the list of
//   files in PRECACHE), so the app opens with the computer asleep, off the Wi-Fi or with the tunnel
//   down, and says so instead of showing the browser's error page. A new build installs beside
//   the old one, takes over at once, and the page offers a reload; old shells are deleted.
// - Navigations go to the network first (a new build lands), but give up after NETWORK_TIMEOUT_MS
//   (a LAN address for a computer that's gone doesn't fail, it hangs) or on a 5xx (Cloudflare's
//   page for a tunnel that's down), then answer from the cache.
// - Thumbnails (`/m/t/`, signed per pairing and dated) are kept, newest THUMBS_MAX, and only until
//   the date signed into their address: a kept one is never served past it. The page drops them
//   all when the pairing changes (src/phone/api.ts `dropKept`).
// - Nothing else is ever stored or answered from a cache: the API (`/api/`, the bearer token's
//   answers), the screen pictures, the pictures to share and the clips (`/m/v|s|c/`) go to the
//   computer every time, untouched, so a revoke takes effect and sharing gets exactly its file.
const VERSION = "dev";
const PRECACHE = /*PRECACHE*/ [];
const SHELL = `siftshot-shell-${VERSION}`;
const THUMBS = "siftshot-thumbs-v2";
const THUMBS_MAX = 1500;
const NETWORK_TIMEOUT_MS = 4000;
const CORE = ["/", "/manifest.webmanifest", "/icon-180.png", "/icon-192.png", "/icon-512.png"];

self.addEventListener("install", (e) => {
  // Atomic: a shell that can't be cached whole leaves the working one in charge.
  e.waitUntil(caches.open(SHELL).then((c) => c.addAll([...new Set([...CORE, ...PRECACHE])])).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    (async () => {
      for (const k of await caches.keys()) if (k.startsWith("siftshot-") && k !== SHELL && k !== THUMBS) await caches.delete(k);
      // The page's request starts while the worker boots (Safari 15.4+, Chrome).
      await self.registration?.navigationPreload?.enable().catch(() => {});
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("message", (e) => {
  if (e.data?.type === "forget") e.waitUntil?.(caches.delete(THUMBS));
});

function timeout(ms) {
  return new Promise((resolve) => setTimeout(() => resolve(undefined), ms));
}

/** A thumbnail's address is signed until `x` (seconds): past it, a kept copy is never served. */
function expired(url) {
  const x = Number(url.searchParams.get("x"));
  return !(x > 0) || x * 1000 < Date.now();
}

let trimming = null;
function trim() {
  trimming ??= (async () => {
    const c = await caches.open(THUMBS);
    const keys = await c.keys();
    for (const k of keys.slice(0, Math.max(0, keys.length - THUMBS_MAX))) await c.delete(k);
    for (const k of keys.slice(-THUMBS_MAX)) if (expired(new URL(k.url))) await c.delete(k);
  })().finally(() => (trimming = null));
  return trimming;
}

async function thumb(e, url) {
  const c = await caches.open(THUMBS);
  if (!expired(url)) {
    const hit = await c.match(e.request);
    if (hit) return hit;
  }
  const r = await fetch(e.request);
  if (r.ok && r.type === "basic" && !/no-store/.test(r.headers.get("cache-control") ?? "")) {
    e.waitUntil(c.put(e.request, r.clone()).then(trim));
  }
  return r;
}

async function page(e) {
  const kept = () => caches.match("/", { cacheName: SHELL });
  const network = Promise.resolve(e.preloadResponse)
    .then((r) => r ?? fetch(e.request))
    .then(async (r) => {
      if (r.ok && !r.redirected && (r.headers.get("content-type") ?? "").startsWith("text/html")) {
        const copy = r.clone();
        await (await caches.open(SHELL)).put("/", copy);
      }
      return r;
    });
  // Keep the slow answer alive: when it lands it still refreshes the kept page for next time.
  e.waitUntil(network.catch(() => {}));
  try {
    const r = await Promise.race([network, timeout(NETWORK_TIMEOUT_MS)]);
    if (r && r.status < 500) return r;
    // Hung, or the computer's side answered 5xx (tunnel down): the kept shell says what's wrong.
    const k = await kept();
    if (k) return k;
    return r ?? (await network);
  } catch {
    return (await kept()) ?? Response.error();
  }
}

async function file(e, url) {
  // Built files are named by their content: kept forever, the cache first.
  if (url.pathname.startsWith("/assets/")) {
    const hit = await caches.match(e.request, { cacheName: SHELL });
    if (hit) return hit;
  }
  try {
    const r = await fetch(e.request);
    if (r.ok) e.waitUntil(caches.open(SHELL).then((c) => c.put(e.request, r.clone())));
    return r;
  } catch {
    return (await caches.match(e.request, { cacheName: SHELL })) ?? Response.error();
  }
}

self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.origin !== self.location.origin) return;
  if (url.pathname.startsWith("/m/t/")) return e.respondWith(thumb(e, url));
  // The API, pictures, shares and clips: never from a cache, never stored.
  if (url.pathname.startsWith("/api/") || url.pathname.startsWith("/m/")) return;
  if (e.request.mode === "navigate") return e.respondWith(page(e));
  if (url.pathname.startsWith("/assets/") || CORE.includes(url.pathname) || PRECACHE.includes(url.pathname)) {
    return e.respondWith(file(e, url));
  }
});
