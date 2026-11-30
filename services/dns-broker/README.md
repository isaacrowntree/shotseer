# siftshot-dns-broker

The Cloudflare Worker that places the phone library's DNS records (ADR 0024). It alone holds a
token for the zone. Each Siftshot install signs its requests with its own key (ECDSA P-256, kept
in that computer's keychain) and can only:

- point its own name `<install-id>.siftshot.zackdesign.biz` at **private** addresses (RFC 1918,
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

Every request carries `X-Siftshot-Id`, `X-Siftshot-Time`, `X-Siftshot-Nonce` and `X-Siftshot-Sig`.
The signature covers `METHOD\nPATH\nid\ntime\nnonce\nsha256(body)`. The broker refuses a time more
than five minutes off, a nonce it has seen, and anything over the rate limits (60 a minute per
address, 20 per install). A name not refreshed for 90 days is released (its KV entry expires), and
the daily cron removes its records. `proof` is the seam for asking for a Nexxara sign-in at
registration later; it is ignored today.

## Test

```sh
npm install
npm test          # vitest: in-memory KV, rate limiters and a fake Cloudflare API
npm run check     # TypeScript
```

The tests include a signature made by Siftshot's Rust client (`cargo test --lib
mobile::broker::vector -- --ignored --nocapture`), so the two sides agree on the signed text.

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
# 4. Deploy (custom domain siftshot-dns.zackdesign.biz, the daily cleanup cron).
env -u CLOUDFLARE_API_TOKEN direnv exec . npx wrangler deploy
```

Siftshot's builds call `https://siftshot-dns.zackdesign.biz` (`mobile::BROKER`; another build sets
`SIFTSHOT_PHONE_BROKER` and `SIFTSHOT_PHONE_ZONE` at build time, e.g. for `nexxara.media`).

`npm install` may say that `workerd`'s install script was skipped. The tests and `wrangler deploy`
don't need it; `wrangler dev` does (`npm install-scripts approve workerd`).
