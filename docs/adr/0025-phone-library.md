# 0025. The phone library: a web app served over HTTPS on the LAN, named under the build's zone through a DNS broker, paired per phone

- Status: accepted (stream PHONE, 2026-11-30; owner's direction: "assume connectivity", Cloudflare, the zone in the repo, not the UI)
- Date: 2026-11-30

## Context

The owner wants to browse the library from an iPhone on the same network as the Mac running Siftshot, and post
straight to Instagram (Stories, Feed, Reels), WhatsApp and AirDrop through the phone's share sheet.

A web app installed to the home screen (PWA) does this without an App Store app, but only in a **secure context**.
On iOS Safari, three things need HTTPS with a certificate the phone trusts:
- `navigator.share({ files })` (Web Share Level 2), which is how a picture reaches Instagram's share extension;
- service workers, which give the installed app its offline shell and thumbnail cache;
- installing to the home screen as a standalone app with its own storage.

`http://192.168.1.20` is not a secure context. So the questions are which name the phone opens, who vouches for
its certificate, and who may see the library.

## Decision

### 1. A public name, a private address, a real certificate

Each install is **`<install-id>.siftshot.<zone>`**, for example `k3j9x2qa.siftshot.zackdesign.biz`. This is the Plex
`plex.direct` pattern.
- **The zone is fixed per build.** It's `mobile::ZONE` (`zackdesign.biz`) and the broker's address is
  `mobile::BROKER`. A build can override both with `SIFTSHOT_PHONE_ZONE` and `SIFTSHOT_PHONE_BROKER` at build time
  (`nexxara.media` is the likely zone for a released product). Neither is a setting: users never see a zone or a
  token.
- **The install id** is 8 lowercase base32 characters, made once and kept in the settings (`mobile.install_id`), so
  it moves with the settings.
- **The name's A/AAAA record points at the computer's LAN address.** It's kept so whenever that address changes. The
  phone's browser sees an ordinary trusted HTTPS site. The pictures never leave the LAN.
- **The certificate is Let's Encrypt's** for exactly that name, with no wildcard. Siftshot runs ACME itself
  (`instant-acme`, rustls with ring) with a **DNS-01** challenge. The certificate's key is made and kept on the
  computer (0600 files beside the settings); only a signing request leaves it. It is renewed with 30 days left (or the
  last third of a shorter life), and a failed renewal keeps the working certificate.
- **Served by rustls** with the certificate swapped in place on renewal. The server binds **only the LAN addresses**
  (private IPv4 on real adapters, unique-local IPv6; never a VPN, a virtual machine's adapter or a wildcard address).
  It drops peers outside private, link-local and loopback ranges before TLS starts.

### 2. A DNS broker holds the zone's token, not the install

Users won't hold a token for the owner's zone. So the records go through **`services/dns-broker`**, a Cloudflare
Worker that alone holds a Zone · DNS · Edit token (a Worker secret).
- **The install key.** Each install makes an ECDSA P-256 key once and keeps it in the OS keychain (`publish::secrets`).
- **Trust on first use.** `POST /v1/register` binds the install id to that key the first time. Another key is refused
  (409) from then on.
- **Every request is signed** over method, path, id, time, nonce and the body's SHA-256. The broker checks the
  signature, the time (five minutes either way) and that the nonce is new (kept ten minutes).
- **`PUT /v1/address`** sets only the install's own name, and only to private addresses: RFC 1918, 100.64/10,
  link-local, IPv6 ULA and IPv6 link-local. Public addresses are refused.
- **`PUT` and `DELETE /v1/txt`** put up and take down only that name's `_acme-challenge` TXT record (DNS-01 values
  only, at most four at once).
- **Limits.** Rate limits apply per address (60 a minute) and per install (20 a minute). Records have a TTL of 60 s. A
  name not refreshed for **30 days** is released (its KV entry expires) and the daily cron removes its records (90
  days at first; see the addendum "Forget this computer, and 30 days without a heartbeat").
- **A seam for Nexxara.** `register` takes an optional `proof`, so a later version can ask for a Nexxara sign-in
  before giving out a name. It's ignored today.

### 3. Pairing, tokens and the API

- **Off until switched on.** It's in Settings › Phone, the tray's "Phone Library" item, and `siftshot mobile on`.
- **Pairing uses a one-time code.** It's 10 Crockford base32 characters (50 bits), valid for 10 minutes and burned
  after 5 wrong tries. A QR code carries it as `https://<name>:47822/pair#code=…`. The code is in the fragment, which
  browsers never send to a server or in a Referer. It can also be typed, because a home-screen app has its own storage
  and may need pairing on its own. `/api/pair` is also rate-limited (10 tries per address and 30 overall per
  10 minutes).
- **Device tokens.** Each phone gets a long-lived token (32 random bytes), stored only as a keyed BLAKE3 hash in
  `mobile-devices.json` (0600, beside the settings, shared with the CLI under a file lock). Every API call needs it as
  `Authorization: Bearer`. Revoke (Settings or `siftshot mobile revoke`) takes effect on the next request.
- **Pictures and clips** load through `<img>` and `<video>`, which can't send a header, so listings carry **signed
  addresses** (`/m/<kind>/<id>?…&d=<device>&x=<expiry>&s=<signature>`). The signature is a keyed BLAKE3 over device,
  expiry and id. Addresses are valid until the end of the next UTC day, so the phone's cache keeps them for a day.
  They stop working when the device is revoked.
- **Ids, never paths.** An id is a library letter plus the base64url of a library-relative path. It must parse as a
  `RelPath`, no part may start with a dot, the real path (links followed) must stay inside the library, and it must
  be a photo or clip file, or for days a folder. The web app's own files come only from the embedded build
  (`app/dist-phone`, by exact name). Nothing is listed and nothing else is read from disk.
- **Read-only.** Every non-GET `/api/` call is 403. Flagging from the phone will be `POST /api/mark` for devices paired
  with `Scope::Write`, which exists in the store but is never granted yet.
- **Sharing** renders through the export path (`develop::export::export`): the edit, the colour profile, camera
  details and shot time. It never includes GPS or the place, which Instagram would publish. The phone chooses
  **2048 px** (the default) or full size, and the owner's active watermarks (off by default). Renders are cached in
  memory, two at a time.

### 4. Security notes

- **CSRF doesn't apply.** Browsers attach cookies by themselves, but never an `Authorization` header, and there are
  no cookies. **CORS is closed**: no `Access-Control-*` header is ever sent, a request whose `Origin` isn't this
  server is refused, and the `Host` must be the library's name. Every answer carries HSTS, `nosniff`,
  `no-referrer`, `X-Frame-Options: DENY` and CORP same-origin. The page has a strict CSP (`'self'` only,
  `frame-ancestors 'none'`).
- **On café Wi-Fi** the server isn't running unless the owner switched it on, and then nobody gets in without
  pairing. The QR code is shown on the owner's screen for 10 minutes, and a code is single-use. A neighbour can see
  that a name points at a private address, and nothing more.
- **What the public name reveals.** The name and its private address are in public DNS, and the name is in
  Certificate Transparency logs. They say a Siftshot install exists on some private network, not where or whose.
- **A stolen install key** can move only its own name, only to private addresses, and only place that name's
  challenge record. It can't touch any other record in the zone or point anything at the internet. With such a key
  someone on the *same* LAN could get a certificate for that name and impersonate the server, but pairing and device
  tokens still decide what anyone sees. Phones would hand that impostor their token, so revoke the phones and choose
  a new install id.
- **A stolen broker token** is the owner's risk for one zone. It's a Worker secret and can be rotated without any
  install changing.

### 5. Discovery and DNS rebinding

Bonjour advertises **`_siftshot-phone._tcp`** with the address in a TXT record, for a later native app. A browser
can't browse Bonjour, and `_siftshot._tcp` is sync's: its browser would take the phone server for a main library.

Some routers drop DNS answers that are private addresses for public names (DNS-rebinding protection; dnsmasq's
`stop-dns-rebind`, Fritz!Box, pfSense, OpenWrt). The phone then can't find the name at all, and no page of ours can
run to say so. The computer asks its own resolver, as the phone will, and if the name hasn't resolved to its
address three minutes after it was set, Settings › Phone says so. The fixes are to allow the zone in the router's
rebinding protection, or to set the phone's DNS to 1.1.1.1.

### 6. Reaching it away from home

See the addendum below: tunnel mode (built in stream TUNNEL).

## Alternatives rejected

- **A local CA.** Siftshot makes a private CA, the phone installs a `.mobileconfig` profile and turns on full trust
  under Settings › General › About › Certificate Trust Settings. This works offline at venues and needs no
  infrastructure, but it's a long setup on every phone and teaches people to trust profiles. Name constraints limit
  the damage of a stolen CA key only where iOS enforces them. The owner chose connectivity: "I would rather use
  Cloudflare and assume connectivity".
- **The owner's own Cloudflare token in the app**, with a zone setting. Every user would need a domain on Cloudflare
  and a scoped token, and the app would hold a credential that can rewrite a whole zone. The broker keeps that token
  in one place and gives each install exactly one name.
- **A wildcard certificate shared by every install** (`*.siftshot.<zone>`). Its key would have to ship to every
  computer, so one leak impersonates everyone. Per-install certificates through DNS-01 keep each key on its machine.
- **Plain HTTP on the LAN.** No share sheet with files, no service worker, no install.
- **A native iOS app.** App Store distribution and a second code base; the PWA covers browsing and sharing.

## Consequences

- **Setup for the owner:** switch on Phone in Settings, scan the QR code, then Add to Home Screen. No profile to
  install, no token to type.
- **The first start needs the internet:** the broker, and about a minute for Let's Encrypt. After that, renewals and
  address changes need it now and then. Serving the phone never does.
- **The broker must be deployed before anyone can use the feature** (`services/dns-broker/README.md`). Moving the
  settings to a new computer moves the install id but not the install key (it stays in the old keychain), so the
  broker refuses the new computer until the name is released after 30 days without a heartbeat, or the binding is
  cleared in the Worker's KV (or the old computer forgets itself first: Settings › Phone › Forget this computer).
- **Let's Encrypt's limits** (50 certificates per registered domain per week) cap new installs on one zone. That's
  fine for the owner. A released product would ask Let's Encrypt for a higher limit or move to a zone of its own.

## Addendum: tunnel mode (stream TUNNEL, 2026-11-30)

### Context

The LAN mode met the field: at a venue in Chiang Mai the Wi-Fi had **client isolation** (the Mac got no ARP and no
ping from the iPhone on the same /22), and the owner runs **Cloudflare WARP** on both devices, which can't reach a
private 10.x address at all. A name that points at a LAN address can't work there, whatever the certificate. The
owner asked for a tunnel mode that works with WARP on.

### Decision

**1. A Cloudflare Tunnel per install, made by the broker.** `POST /v1/tunnel {port}` (signed, fresh, never
replayed, rate-limited and trust-on-first-use, like every other route) finds or makes a remotely managed tunnel
named `siftshot-<install-id>`, sets its only ingress to `http://127.0.0.1:<port>` (anything else answers 404), points
the proxied CNAME `siftshot-<install-id>.<zone>` → `<tunnel-id>.cfargotunnel.com`, and returns the connector's
token. One tunnel per install, found by its name, so asking again is idempotent; a new port only moves the ingress.
The broker uses a second token for this (`CF_TUNNEL_TOKEN`: Account · Cloudflare Tunnel · Edit and Zone · DNS · Edit),
so the LAN routes keep their narrower one. The daily cron removes the tunnel (its connections first) and the CNAME of
every install released after 90 days (30 since the addendum below).

**2. Tunnels are given out by hand** (the Worker secret `TUNNEL_INSTALLS`, comma-separated install ids; `*` for
all; a secret so the repo never names a live tunnel). This differs from the LAN names on purpose. A LAN name can only point at a private address, so a stranger
who registers an id gains nothing. A tunnel's name is public and serves whatever its connector serves, so an open
`/v1/tunnel` would hand anyone free hosting under the owner's domain, with a Cloudflare certificate (phishing on
`siftshot-xxxx.zackdesign.biz`). An install not on the list gets 403, and Automatic mode quietly stays on the LAN.
A released product would gate this on the Nexxara sign-in (`register`'s `proof` seam) instead of a list.

**3. The name is one level under the zone: `siftshot-<install-id>.<zone>`.** The tunnel's hostname must be proxied,
so the phone's TLS ends at Cloudflare's edge with Cloudflare's certificate. On the free plan that's Universal SSL,
which covers `<zone>` and `*.<zone>` only; `<id>.siftshot.<zone>` would have no edge certificate (Advanced
Certificate Manager or Total TLS would cost money). The LAN name `<id>.siftshot.<zone>` stays as it is for LAN mode,
where the certificate is our own from Let's Encrypt. Tunnel mode needs no ACME at all.

**4. cloudflared as a component.** `cloudflared` (Apache-2.0) is downloaded like uv: the newest GitHub release, the
asset for this OS and architecture (`darwin-arm64.tgz`, `linux-amd64`, `windows-amd64.exe`…; Windows on Arm runs
the x64 one), checked against GitHub's published SHA-256 (no checksum, no install), into the components folder.
One on PATH (Homebrew's) is used when there's no own copy. It's listed in Settings › Components only once a tunnel
mode is chosen or it's installed, and the runner downloads it in the background the first time a tunnel mode needs
it (choosing the mode is the ask).

**5. The connector is a supervised child.** `mobile::tunnel::Supervisor` runs `cloudflared tunnel --no-autoupdate
run` while a tunnel mode is on, restarts it with backoff (2 s doubling to 2 min, reset after a minute of health),
counts its edge connections from its log ("Registered tunnel connection"), and stops it when the mode changes, the
phone library is switched off, or Siftshot quits (`RunEvent::Exit`). Its process id is kept in
`mobile/cloudflared.pid`; a copy left by a crash is stopped at the next start, only if that process is still a
`cloudflared`. **The token** is kept in the OS keychain (`phone library tunnel token`), so the tunnel comes up even
when the broker can't be reached; never in the settings. It's passed in the child's environment (`TUNNEL_TOKEN`),
never on the command line (`ps` shows arguments to every user), and every logged line of cloudflared's has it
blanked. A broker 403/503 deletes the stored token and stops the connector.

**6. A loopback plain-HTTP listener for the tunnel, not the TLS listener with `noTLSVerify`.** cloudflared forwards
to `http://127.0.0.1:<tunnel_port>` (Settings `mobile.tunnel_port`, 47823), served by `server::serve_plain`: the same
`Api`, answering only to the tunnel's name, accepting only loopback peers.
- The alternative, the existing TLS listener with `noTLSVerify`, would need a LAN certificate (ACME, a minute and
  the LAN name's DNS) before the tunnel could serve anything. It would also only exist on LAN addresses (none on
  a hotspot with no LAN, and cloudflared would connect to a LAN address, not loopback), and would verify nothing:
  `noTLSVerify` is plain text with extra steps.
- The plain hop never leaves the computer. The phone's TLS ends at Cloudflare, and cloudflared's own connection to
  the edge is encrypted. The only party added is Cloudflare itself (see the threat model).
- Behind the tunnel, the phone's address for pairing's per-address limit and "last seen" is Cloudflare's
  `Cf-Connecting-IP`, believed only on that loopback listener (`Api::behind_tunnel`). Otherwise every phone would
  share 127.0.0.1's ten tries.

**7. Three modes** (`MobileSettings.reach`; Settings › Phone; `siftshot mobile on --mode auto|tunnel|lan`):
- **On this network** (`lan`): as before.
- **Anywhere** (`tunnel`): only the tunnel; no LAN listeners, no LAN DNS record, no certificate of ours.
- **Automatic** (`auto`, the default and the recommendation): both. Phones are given the tunnel's address, which
  works on any network, with WARP on, and on Wi-Fi that isolates clients. The LAN serves as the fallback while the
  tunnel isn't up (broker unreachable, not on the list, cloudflared not downloaded yet), and the QR code then
  carries the LAN address. `mobile::primary` is the one rule for which address the QR code, `Status.url` and the
  CLI give.

The PWA uses relative addresses only, so it works under either name. A home-screen app keeps storage per origin,
so a phone paired under one name pairs once more under the other. Device tokens are shared, so a token from either
name works on both, and Revoke stops both.

**8. Large files through the tunnel.** The screen picture and the shared picture stay 2048 px by default; full
size is a choice in the phone's ⚙︎. Files go out in 256 KiB writes, with `Content-Length` and ranges for clips, so
Cloudflare streams them. Responses are `Cache-Control: private`, so the edge never caches a picture. Cloudflare's
100-second limit on the first byte doesn't bite: renders take seconds.

### Threat model

- **The name is public**, like the LAN name. Unlike it, it is *reachable* from the internet: anyone can open
  `https://siftshot-<id>.<zone>`. What they get is the web app's shell and 401s. Every `/api/` call still needs a
  paired device's bearer token. Every picture needs a signed address bound to a device that is still paired.
  Pairing needs a one-time code that the owner shows on their own screen for 10 minutes, and it's rate-limited per
  client address (Cloudflare's view) and overall. Read-only, Host and Origin checks, no CORS, and the security
  headers are unchanged. **A public name doesn't make the library public.**
- **Guessing.** An install id is 40 random bits, and the code is 50 bits with 5 tries. Brute force through the
  tunnel meets Cloudflare's edge first, then the per-address and overall pairing limits.
- **Cloudflare sees the traffic.** TLS ends at its edge, so pictures, listings and bearer tokens are visible to
  Cloudflare in transit. That's the price of a proxied name, and the owner already trusts Cloudflare with WARP. LAN
  mode keeps pictures off the internet entirely, for people who want that.
- **A stolen connector token** lets someone run a connector for this install's tunnel and receive some of its
  requests, including phones' bearer tokens. Treat it like the install key: it lives in the keychain, never in a
  file or a log. Fix it by revoking the phones and rotating the token (remove the install from
  `TUNNEL_INSTALLS`, which deletes the stored token at the next ask; delete the tunnel in the dashboard; put the
  install back and the broker makes a new tunnel and token).
- **A stolen `CF_TUNNEL_TOKEN`** (a Worker secret) can make tunnels and DNS records in the owner's account and
  zone. It's scoped to that account's tunnels and that one zone, and it's rotated without any install changing.
- **Cloudflare Access as a second factor** (documented, not built). An Access application on `siftshot-<id>.<zone>`,
  with an email one-time PIN or Google login, would keep even the shell and the pairing endpoint away from anyone
  but the owner's email address. Costs: the home-screen app has its own cookie jar, so it signs in to Access on its
  own. Sessions expire (set a long session duration). The `CF_Authorization` cookie is same-origin, so `<img>`,
  `<video>`, `fetch` and the service worker carry it. A share that fetches a file after the session expired fails
  until the app reloads. Pairing and tokens stay as they are behind it. It's worth adding when the library is
  shared beyond the owner or when the install id may have leaked; for one owner, pairing is the gate.

### Consequences

- WARP on, hotel Wi-Fi, mobile data: the phone opens `https://siftshot-<id>.<zone>` and it works, as long as the Mac
  is awake, online and running Siftshot.
- Pictures travel through Cloudflare in tunnel modes. They're slower than on the LAN, and full-size originals
  more so.
- **The broker must be redeployed** with `ACCOUNT_ID` and the `TUNNEL_INSTALLS` and `CF_TUNNEL_TOKEN` secrets before a
  tunnel mode can come up (`services/dns-broker/README.md`). Until then Automatic stays on the LAN and says why.
- New installs default to Automatic. An existing settings file keeps its `reach` (the owner's says `lan`), so the
  switch is made in Settings › Phone or with `siftshot mobile on --mode auto`.

## Addendum: the library timeline, picks first, and the installed app (stream PWA2, 2026-11-30)

### Context

The owner asked for the phone to open on the whole library, newest first, like Apple Photos or Google Photos,
rather than a list of days, and for **picks only to be the default** everywhere. Separately, the PWA was compared
with Rampset's, which has had more work as a Home Screen app (docs/research/pwa-from-rampset.md).

### Decision

- **`GET /api/timeline/days?picks=`** and **`GET /api/timeline?picks=&at=YYYY-MM-DD|after=<cursor>&limit=`**
  (`mobile::timeline`). The index is built from the libraries' catalogs and `flags.json`, never by walking a library
  per request: kept in memory, rebuilt when a flags file's time changes (a pick made on the computer shows at once),
  first from the saved catalogs (the drive is read then only for a library never catalogued), and read from the
  drive again in the background when older than five minutes. The phone lays out the whole timeline from the day
  counts and asks for pages of shots as they come into view, by day or by cursor. Cursors are positions (shot time
  and file), so a page asked for after an import still continues where the last ended; every answer carries the
  index's `version`, and the phone lays out again when it changes. A shot whose files went since the catalog was read
  is `null` in its page, so positions never shift. Pages are built like a day's shots (marks, edit stamps, signed
  addresses), at most 300.
- **`picks=1`** is the server's filter on the timeline, days (counted from the index), a day, a collection and
  search. The phone defaults to it and remembers All per paired device. No client-side filtering of a full list.
- **The service worker** keeps the build's whole shell (versioned per build), never the API or shared files,
  thumbnails only until their signed date and only for the pairing that fetched them; navigations time out to the
  kept page. **Headers:** the CSP is on every file of the app (it governs the worker too); `Permissions-Policy` and
  `Cross-Origin-Opener-Policy: same-origin` on every answer.

### Consequences

- The timeline costs one index per computer in memory (a few hundred bytes per shot) and a background catalog
  refresh every five minutes while a phone browses. A library never catalogued is read once, on the first request.
- Shots on the timeline are ordered by the catalog's time (camera-local), not the Days view's stack order.
- Both origins (LAN, tunnel) remain separate apps on the phone: their own worker, kept pictures and pairing.


## Addendum: Forget this computer, and 30 days without a heartbeat (stream FORGET, 2026-11-30)

### Context

Switching the phone library off stopped the server and cloudflared, but at Cloudflare everything stayed: the tunnel
`siftshot-<id>`, its proxied CNAME `siftshot-<id>.<zone>`, the LAN A/AAAA `<id>.siftshot.<zone>`, any
`_acme-challenge` TXT and the broker's KV `install:<id>` entry. Only the broker's 90-day expiry and its daily cron
removed them. There was no way to say "this computer is done" (sold, wiped, or starting again), and 90 days was long
for a public name to outlive its computer. The owner asked for both: a forget, and **30 days**, counted only from
the last use, never from registration ("only expire if unused").

### Decision

**1. Released after 30 days without a heartbeat; a heartbeat is sent daily while the phone library is on.**
`STALE_DAYS = 30` (one constant in the broker, mirrored as `mobile::STALE_DAYS` on the computer). Every signed
request that refreshes the install (register, address, tunnel and the new **`POST /v1/heartbeat`**) renews the KV
entry's expiry to 30 days from then; the entry's `created` is kept but never counts. While the phone library is on,
the runner sends a heartbeat at least every 12 hours of wall-clock time (`mobile::Heartbeat`, `HEARTBEAT`; a Mac's
monotonic clock stands still while it sleeps, so the 6-hour re-register alone could stretch to days), and any other
refresh counts as one. A failed heartbeat is tried again ten minutes later; a broker that answers 404 (deployed
before this route) is sent a register instead; a broker that no longer knows the install (released while the Mac
was off for over 30 days) gets a register, which binds the name again, and the records and tunnel are put back at
once. So an install that is on is never released, whatever its addresses do; only one not heard from for 30 days
(library off, computer gone or wiped) is, and the cron then removes its records, tunnel and CNAME. Phones being
served count through the Mac's heartbeat: the library is on whenever it serves them.

**2. `DELETE /v1/install`** (signed, fresh, never replayed, rate-limited like every route). For the signing
install only, it removes the tunnel (its connections first), the tunnel CNAME, the A/AAAA records, any
`_acme-challenge` TXT and the KV entry, so the id is free for anyone. Cloudflare first, the entry last: a request
that fails half way leaves the install registered to ask again. It is **idempotent**: the forgotten key is kept as
`forgot:<id>` for 30 days, so a retry signed by it answers 200 with nothing removed; once another install registers
the id, the old key is refused. The daily cron and this route share one function, `removeInstall` (the cron finds
the ids of released installs among the LAN records, the tunnels and the tunnel CNAMEs, then removes each).

**3. Forget this computer** (Settings › Phone, behind a confirm that lists what goes; `siftshot mobile forget
[--yes] [--dry-run] [--json]`; `mobile::forget`). In order: switch off (the app's runner waits for a tick in
progress and stops cloudflared, so no tick that read "on" can re-create anything after the delete; the CLI waits for
the running app to report off, then stops a leftover cloudflared); ask the broker; revoke every phone (the devices
file goes, with its media key and any code shown); delete the tunnel token and the install key from the keychain;
delete the certificate, its key, the ACME accounts and the runner's leftovers; make a new install id; report. When
the broker can't be reached the local part still happens: the id goes into `mobile-forget-pending.json` beside the
settings and the old signing key into the keychain as `phone library forget key <id>`, and the runner tries again
when the app starts and every ten minutes until the broker says done (or no longer knows the install); then both
go. `Status.forget_pending` shows what's waiting.

**4. Switching off is not forgetting.** Off leaves every record and the tunnel as they are, so switching on again
resumes at once at the same address, with the phones' home-screen apps still paired and working; the computer just
stops sending heartbeats, and 30 days later the broker cleans up by itself.

### Consequences

- An install off for over 30 days comes back under the same id (the computer keeps it and its key), re-registered on
  the first look; a certificate still valid is used again, the tunnel is made anew.
- A computer whose settings were copied elsewhere frees its name 30 days after the old computer stops, or at once
  when the old computer forgets itself.
- **The broker must be redeployed** for `/v1/heartbeat`, `DELETE /v1/install` and the 30 days
  (`services/dns-broker/README.md`). Until then the computer falls back to registering as its heartbeat, and a
  forget's Cloudflare part waits (pending) until the new broker answers.
