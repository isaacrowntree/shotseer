// Siftshot phone library's service worker (ADR 0024): the app's shell works offline (it says the
// computer can't be reached) and recently seen thumbnails stay on the phone. API answers, shared
// pictures and clips are never kept: they're fetched fresh each time.
const SHELL = "siftshot-shell-v1";
const THUMBS = "siftshot-thumbs-v1";
const THUMBS_MAX = 1500;
const SHELL_FILES = ["/", "/manifest.webmanifest", "/icon-180.png", "/icon-192.png", "/icon-512.png"];

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(SHELL).then((c) => c.addAll(SHELL_FILES)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== SHELL && k !== THUMBS).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

async function trim() {
  const c = await caches.open(THUMBS);
  const keys = await c.keys();
  for (const k of keys.slice(0, Math.max(0, keys.length - THUMBS_MAX))) await c.delete(k);
}

self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.origin !== self.location.origin) return;
  if (url.pathname.startsWith("/m/t/")) {
    // Thumbnails: the phone's copy first (the address holds the edit's stamp, so an edit is a new one).
    e.respondWith(
      caches.open(THUMBS).then(async (c) => {
        const hit = await c.match(e.request);
        if (hit) return hit;
        const r = await fetch(e.request);
        if (r.ok) {
          await c.put(e.request, r.clone());
          trim();
        }
        return r;
      }),
    );
    return;
  }
  if (url.pathname.startsWith("/api/") || url.pathname.startsWith("/m/")) return;
  // The shell: the network first (a new version), the kept copy when the computer can't be reached.
  const page = e.request.mode === "navigate";
  e.respondWith(
    fetch(e.request)
      .then(async (r) => {
        if (r.ok && (page || url.pathname.startsWith("/assets/") || SHELL_FILES.includes(url.pathname))) {
          const c = await caches.open(SHELL);
          await c.put(page ? "/" : e.request, r.clone());
        }
        return r;
      })
      .catch(async () => (await caches.match(page ? "/" : e.request)) || Response.error()),
  );
});
