# The phone library's PWA, with ideas from Rampset's (stream PWA2)

Rampset (`~/src/personal/rampset`, a Next.js PWA on Cloudflare Workers) is an offline-first gym log that has had a
lot of work go into being a good Home Screen app on an iPhone. This note goes through what it does
(`public/sw.js`, `public/_headers`, `app/layout.tsx`, `src/components/{ServiceWorkerRegistrar,SwipeBack,SyncEngine,RestTimer}.tsx`,
`src/lib/{install,installPrompt}.ts`, `src/server/securityHeaders.ts`, `e2e/{lifecycle,security,install}.spec.ts`,
`e2e/network.ts`) and decides, for each idea, whether the phone library (ADR 0025, `app/frontend/src/phone`,
`src/mobile`) takes it.

The two apps differ in ways that matter. Rampset's data lives on the phone (IndexedDB) and the server is a sync
peer. The phone library is a **read-only window onto a computer**: nothing is worth showing without the computer,
every answer belongs to one paired phone (bearer token, signed and dated picture addresses), a revoke must take
effect, and it is served from two origins (`<id>.shotseer.<zone>:47822` on the LAN, `shotseer-<id>.<zone>` through
the tunnel), each its own service worker and storage. Sharing must keep working: iOS opens the share sheet only
straight after a tap, so the file is fetched before the tap (`share.ts`) and the service worker must never get in
its way.

## Inventory

| Rampset technique | Phone library before | Decision |
|---|---|---|
| **SW lifecycle**: `skipWaiting` + `clients.claim`, versioned cache name, old caches deleted on activate | had all three, but the version (`shotseer-shell-v1`) never changed, so old hashed assets piled up in one cache | **Adapt.** The build stamps `sw.js` with a version made from every file's content and the list of files (`scripts/phone-build.mjs`, run by `vite.phone.config.ts`): a new build is a new worker and a new cache, the old one is deleted. |
| **Atomic shell install** (`addAll` of the core, fail install if it can't) and **precaching every page's assets** (`cacheAssetsOf`), so a cold offline launch works | `addAll` of the page and icons only; scripts and styles were kept only after an online load fetched them | **Port.** The whole build (page, `/assets/*`, icons, manifest, launch screens) is precached atomically; a shell that can't be kept whole leaves the working worker in charge. |
| **"New version, reload"** | none (a new build took over silently) | **Adapt.** Rampset reloads silently; here the page shows "Shotseer on this phone was updated. Reload" when a new worker takes over a page that already had one, so a share in progress is never cut off. |
| **Navigation preload** | none | **Port** (Safari 15.4+, Chrome): enabled on activate, used for navigations. |
| **Network-first navigations with a timeout** (3 s: dead zones hang, they don't fail), slow answer still refreshes the cache | network-first with no timeout: a LAN address for a sleeping computer hung until the OS gave up | **Port** (4 s). Also: a 5xx (Cloudflare's 502/530 when the tunnel or the computer is down) is answered with the kept page, and never kept. |
| **API never cached** (`/api/` passes through; `Cache-Control: private, no-store` on the API) | `/api/` and `/m/` passed through; API answers `no-store` | **Keep.** Checked now by tests (below). The screen pictures, shares and clips (`/m/v|s|c/`) also pass through untouched, which is what keeps sharing and ranges for clips exactly as they were. |
| **Cache-first static assets** with a size cap | thumbnails cache-first, 1500 entries; the trim listed every key on every put | **Adapt.** Thumbnails stay cache-first and capped, trimmed once at a time, and a kept thumbnail is **never served past the date signed into its address** (`x=`), nor kept when the computer said `no-store` or refused it. All kept thumbnails are dropped whenever the pairing changes (paired again, a 401 from a revoke, forgotten), from the page (`api.ts dropKept`) or by a `forget` message to the worker. |
| **API network-first with an offline fallback** (asked about; Rampset doesn't) | none | **Skip.** Listings are one paired phone's live view of the library; a cached copy would outlive a revoke and show picks taken back on the computer. Offline, the app opens and says the computer can't be reached; thumbnails seen lately still show. |
| **Network-state UI** (Rampset: sync status) | an error with Try again | **Adapt.** A banner while the phone is offline; back online, a failed view loads again by itself. |
| **iOS standalone polish**: `apple-mobile-web-app-*`, status bar `black-translucent`, theme colour, `viewport-fit=cover`, safe-area insets, launch images, `interactive-widget`, standalone rubber-band, no tap highlight / callouts on chrome, `touch-action: manipulation` | meta tags, theme colour, `viewport-fit=cover`, top and bottom insets | **Port the rest.** Launch screens for every current iPhone in the page's colour (generated at build time as solid PNGs, a few KB each, nothing binary committed), left and right insets (landscape), `interactive-widget=resizes-content`, `format-detection` off, the bounce back in the installed app, no grey tap flash or chrome selection, no double-tap delay on controls. Manifest `id` and `launch_handler: focus-existing`. |
| **Standalone detection** | none | **Port** (`display-mode: standalone` or `navigator.standalone`): the install card never shows in the installed app. |
| **Install prompts**: Chromium's `beforeinstallprompt` button, iOS Share-sheet steps, in-app browsers told to open Safari/Chrome, never nags | the user doc only | **Port** (`logic.installRoute`, `pwa.svelte.ts`, `Install.svelte`), with the phone library's own caveat: the Home Screen app keeps its own storage, so it may ask for a new pairing code once. |
| **Swipe back** from the left edge, following the finger | none (iOS standalone has no back gesture; the app used history, so Android's back worked) | **Port** for pushed views (a day, a collection, results). Not in the loupe, where sideways swipes move between photos. |
| **Scroll restoration** | none: back from a day lost the place | **Port** (manual `history.scrollRestoration`, a position per tab and view). The timeline stays mounted under the other views, so its place and pictures survive a visit to Days. |
| **Resume handling** (SyncEngine: a Home Screen app is frozen and thawed, not remounted) | listings loaded once per launch; signed addresses could expire in a phone left open for days | **Port.** Back from the background after 5 minutes the pairing is checked (a revoke shows at once); after 12 hours the listings load again (fresh signed addresses); the worker looks for a new version on every return. |
| **Haptics** (`navigator.vibrate` at the rest bell) | none | **Skip.** iOS Safari has no vibration API, and a read-only browser has no moment that needs one. |
| **Wake lock, notifications** (RestTimer) | none | **Skip.** Nothing runs in the background or needs the screen kept on. |
| **Security headers**: CSP, `nosniff`, `Referrer-Policy`, `Permissions-Policy`, HSTS, COOP, on every response | strict CSP on the page only; HSTS, `nosniff`, `no-referrer`, `X-Frame-Options: DENY`, CORP on every answer | **Adapt and tighten.** The CSP (already stricter than Rampset's: no `'unsafe-inline'` scripts, `base-uri 'none'`, `form-action 'none'`) now goes on **every file of the app**, which is what holds the service worker to it (a worker's policy is its own script's). Added on every answer: `Permissions-Policy` (camera, microphone, location, payment, USB, serial, Bluetooth, HID off; Web Share left alone) and `Cross-Origin-Opener-Policy: same-origin`. |
| **e2e lifecycle / security / network suites** (Playwright, offline / flappy / slow networks at the context level) | `phone-test.mjs` (page logic) and the Rust API tests | **Adapt.** No Playwright here. `scripts/phone-sw-test.mjs` runs the real `sw.js` in Node against a fake Cache Storage and a scriptable network (online, offline, hung, flappy, the tunnel's 502): install, take-over, clean-up, the API and shared files never cached, thumbnails dated and capped and dropped on forget, offline / hung / 5xx / flappy launches, navigation preload. Run by `phone-test.mjs`, so by `cargo xtask check`. `scripts/phone-browser-test.mjs` (opt-in) drives the built app in headless Chrome over the DevTools protocol against a mock computer with the real CSP. Rust: `mobile::tests` checks the headers and that the API is never cacheable. |

## Also in this stream (the owner's asks)

- **One library timeline** (`src/mobile/timeline.rs`, `Timeline.svelte`): the app opens on every shot, newest
  first, as Apple Photos and Google Photos do; Days, Collections and Search are tabs. The server builds an index from
  the libraries' catalogs and flags (never a walk per request: kept in memory, rebuilt when a flags file changes,
  read from the drive again in the background every five minutes while used) and serves `GET /api/timeline/days`
  (each day and its count: the phone lays out the whole timeline, scroll bar and month scrubber before a picture
  loads) and `GET /api/timeline?at=YYYY-MM-DD|after=<cursor>&limit=` (a page; cursors are positions, not offsets).
  The phone draws only the rows near the screen, fetches pages as they come into view, has a sticky day header, a
  month scrubber, pinch for 2 to 7 columns, and selection by tap or sideways drag across days (up to 10).
- **Picks only by default**, everywhere: a Picks / All switch in the header, remembered per paired phone; the
  server filters (`picks=1` on the timeline, days, a day, collections and search).
