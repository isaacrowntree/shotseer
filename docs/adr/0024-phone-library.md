# 0024. The phone library: a web app served over HTTPS on the LAN, named under the build's zone through a DNS broker, paired per phone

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
  name not refreshed for **90 days** is released (its KV entry expires) and the daily cron removes its records.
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

### 6. Later: reaching it away from home

`mobile::Reach` has one value, `Lan`. A Cloudflare Tunnel mode (`cloudflared`) would be another: a name and
certificate at Cloudflare's edge, with the same API, pairing and tokens behind it. Not built.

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
  broker refuses the new computer until the name is released after 90 days or the binding is cleared in the
  Worker's KV.
- **Let's Encrypt's limits** (50 certificates per registered domain per week) cap new installs on one zone. That's
  fine for the owner. A released product would ask Let's Encrypt for a higher limit or move to a zone of its own.
