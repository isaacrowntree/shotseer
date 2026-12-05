# shotseer-dns-broker

The Cloudflare Worker that places the phone library's DNS records (ADR 0025). It alone holds a
token for the zone. Each Shotseer install signs its requests with its own key (ECDSA P-256, kept
in that computer's keychain) and can only:

- point its own name `<install-id>.shotseer.zackdesign.biz` at **private** addresses (RFC 1918,
  100.64/10, link-local, IPv6 ULA and link-local); public addresses are refused;
- add and clear that name's `_acme-challenge` TXT record, for Let's Encrypt's DNS-01 check.

The install runs ACME itself (instant-acme), so the certificate and its key never leave the Mac.
The broker never sees them.

| Route | Body | What it does |
|---|---|---|
| `POST /v1/register` | `{id, key, proof?}` | binds the id to the key the first time (trust on first use) |
| `PUT /v1/address` | `{ips: [...]}` | sets A/AAAA (TTL 60) |
| `PUT /v1/txt` | `{value}` | adds a challenge value |
| `DELETE /v1/txt` | `{}` | removes every challenge value |
| `POST /v1/heartbeat` | `{}` | "still in use": renews the install's entry (30 days from now), answers `{host, released_after_days}` |
| `DELETE /v1/install` | `{}` | forgets the install (Shotseer's "Forget this computer"): removes its tunnel (connections first), tunnel CNAME, A/AAAA, `_acme-challenge` TXT and KV entry, so the id is free; answers `{id, removed: {tunnels, cnames, records}, forgotten: true}`. Idempotent: asked again with the same key, 200 with nothing removed (the key is kept as `forgot:<id>` for 30 days, and refused once another install registers the id) |
| `POST /v1/tunnel` | `{port}` | tunnel mode (ADR 0025 addendum): finds or makes the install's Cloudflare Tunnel `shotseer-<id>` (remotely managed), sets its only ingress to `http://127.0.0.1:<port>`, points the proxied CNAME `shotseer-<id>.zackdesign.biz` → `<tunnel-id>.cfargotunnel.com`, and returns `{host, tunnel, token}` (the connector's token). Only for installs in `TUNNEL_INSTALLS`; 503 without `CF_TUNNEL_TOKEN`/`ACCOUNT_ID` |

Every request carries `X-Shotseer-Id`, `X-Shotseer-Time`, `X-Shotseer-Nonce` and `X-Shotseer-Sig`.
The signature covers `METHOD\nPATH\nid\ntime\nnonce\nsha256(body)`. The broker refuses a time more
than five minutes off, a nonce it has seen, and anything over the rate limits (60 a minute per
address, 20 per install). `proof` is the seam for asking for a Nexxara sign-in at registration later; it is ignored
today.

**Released after 30 days without a heartbeat; a heartbeat is sent daily while the phone library is on.** Every signed
`register`, `address`, `tunnel` or `heartbeat` request renews the install's KV entry to expire `STALE_DAYS` (30) days
later; registration age never counts. Shotseer sends `POST /v1/heartbeat` at least every 12 hours while its phone
library is on, so an install in use is never released. When an entry expires (library off, computer gone or wiped
for 30 days), the daily cron (`scheduled`) removes that install's records, tunnel (connections first) and tunnel
CNAME, with the same `removeInstall` that `DELETE /v1/install` uses. Switching the library off removes nothing, so
switching on again resumes at once at the same address.

**Why tunnels are given out by hand.** A LAN name can only point at a private address, so anyone may register one.
A tunnel's name is public and serves whatever its connector serves: an open `/v1/tunnel` would give anyone hosting
under zackdesign.biz with a Cloudflare certificate. So the secret `TUNNEL_INSTALLS` lists the install ids
that may have one; `*` opens it to every registered install. It's a secret, not a `[vars]` entry, because a tunnel's
public name is made from its install id: the repo never names a live one.

**Why `shotseer-<id>.zackdesign.biz` and not `<id>.shotseer.zackdesign.biz`.** The tunnel's name is proxied, so the
phone's TLS ends at Cloudflare's edge, and the free Universal SSL certificate covers only `zackdesign.biz` and
`*.zackdesign.biz`. The LAN names keep `<id>.shotseer.…`; their certificates are the installs' own.

## Test

```sh
npm install
npm test          # vitest: in-memory KV, rate limiters and a fake Cloudflare API
npm run check     # TypeScript
```

The tests include a signature made by Shotseer's Rust client (`cargo test --lib
mobile::broker::vector -- --ignored --nocapture`), so the two sides agree on the signed text.

## Tokens

| Secret | Permissions | Used for |
|---|---|---|
| `CF_API_TOKEN` | Zone › DNS › Edit, zone resources: Include › Specific zone › zackdesign.biz | LAN names (A/AAAA, ACME TXT) and their cleanup |
| `CF_TUNNEL_TOKEN` | Account › Cloudflare Tunnel › Edit, account resources: Include › the zackdesign account (`8ac5313eae82081abe485a2749aeb3a6`); and Zone › DNS › Edit, zone resources: Include › Specific zone › zackdesign.biz | `/v1/tunnel` (create/list tunnels, PUT configuration, GET token) and its CNAMEs; the tunnel cleanup |

Create `CF_TUNNEL_TOKEN` at dash.cloudflare.com › My Profile › API Tokens › Create Token › Custom token (signed in as
the owner's Cloudflare login). Add a client IP filter or TTL if wanted; nothing else. "Cloudflare Tunnel Edit" includes
reading tunnels and their tokens.

## Deploy (with the owner, not from CI)

`~/src/personal` is bound to the `zackdesign` Wrangler profile. Run from this folder:

```sh
cd services/dns-broker
npm install
# 1. The KV namespace: put the printed id into wrangler.toml's [[kv_namespaces]].
env -u CLOUDFLARE_API_TOKEN direnv exec . npx wrangler kv namespace create INSTALLS
# 2. zackdesign.biz's zone id (dashboard › zackdesign.biz › Overview › API) into wrangler.toml's ZONE_ID.
# 3. The token: a Cloudflare API token with Zone · DNS · Edit on zackdesign.biz only.
env -u CLOUDFLARE_API_TOKEN direnv exec . npx wrangler secret put CF_API_TOKEN
# 4. Tunnel mode: ACCOUNT_ID is in wrangler.toml's [vars]; the installs given a tunnel are a secret (the install id:
#    `shotseer mobile status --json`, the first label of lan_url; several comma-separated):
printf '<install id>' | env -u CLOUDFLARE_API_TOKEN direnv exec . npx wrangler secret put TUNNEL_INSTALLS
#    Then the second token (see Tokens):
env -u CLOUDFLARE_API_TOKEN direnv exec . npx wrangler secret put CF_TUNNEL_TOKEN
# 5. Deploy (custom domain shotseer-dns.zackdesign.biz, the daily cleanup cron).
env -u CLOUDFLARE_API_TOKEN direnv exec . npx wrangler deploy
```

Redeploying an already deployed broker for tunnel mode is steps 4 and 5 only; for heartbeats, `DELETE /v1/install` and
the 30 days, step 5 only (no new secret, binding or variable).

Existing KV entries keep the 90-day expiry they were last written with until their next refresh. The Mac refreshes
within a day while its library is on, so entries in use move to 30 days by themselves; one not refreshed again
expires on its old date. Check it after deploying:

```sh
curl -s -X POST https://shotseer-dns.zackdesign.biz/v1/tunnel      # {"error":"unsigned request"} (401): the route is live
curl -s -X POST https://shotseer-dns.zackdesign.biz/v1/heartbeat   # the same 401 (before this deploy: 404 "not found")
curl -s -X DELETE https://shotseer-dns.zackdesign.biz/v1/install   # the same 401
```

Then switch the Mac to Automatic (`shotseer mobile on --mode auto`); `shotseer mobile status` shows the tunnel.
In the dashboard: Zero Trust › Networks › Tunnels lists `shotseer-<id>` (Healthy once cloudflared runs), and
zackdesign.biz › DNS lists the proxied CNAME `shotseer-<id>`.

To give an install's tunnel back by hand: remove its id from the `TUNNEL_INSTALLS` secret (`wrangler secret put` again; it takes effect at once) (the install deletes its
stored token and stops cloudflared at its next ask), then delete the tunnel and the CNAME in the dashboard.

Shotseer's builds call `https://shotseer-dns.zackdesign.biz` (`mobile::BROKER`; another build sets
`SHOTSEER_PHONE_BROKER` and `SHOTSEER_PHONE_ZONE` at build time, e.g. for `nexxara.media`).

`npm install` may say that `workerd`'s install script was skipped. The tests and `wrangler deploy`
don't need it; `wrangler dev` does (`npm install-scripts approve workerd`).
