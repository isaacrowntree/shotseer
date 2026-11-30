// Siftshot's DNS broker (ADR 0025): the one holder of the zone's Cloudflare token. A Siftshot
// install proves who it is with its own key (ECDSA P-256, made and kept on that computer) and may
// only change its own name, `<id>.siftshot.<zone>`: point it at private (LAN) addresses, and put up
// and take down that name's `_acme-challenge` TXT record for Let's Encrypt's DNS-01 check. The
// install keeps its certificate's key; the broker never sees it.
//
// POST   /v1/register {id, key, proof?}  bind id → key the first time (trust on first use)
// PUT    /v1/address  {ips: [...]}       A/AAAA of the install's name (private ranges only)
// PUT    /v1/txt      {value}            add a challenge value
// DELETE /v1/txt      {}                 remove every challenge value
// POST   /v1/tunnel   {port}             tunnel mode (ADR 0025 addendum): the install's own Cloudflare
//                                        Tunnel `siftshot-<id>`, its ingress to http://127.0.0.1:<port>,
//                                        the proxied CNAME `siftshot-<id>.<zone>`; returns the connector
//                                        token. Only for installs listed in TUNNEL_INSTALLS.
// POST   /v1/heartbeat {}                "still in use": renews the install's entry, nothing else
// DELETE /v1/install  {}                 forget this install (ADR 0025 addendum "Forget this computer"):
//                                        its tunnel, tunnel CNAME, A/AAAA, `_acme-challenge` TXT and KV
//                                        entry, so the id is free. Idempotent: again answers 200.
//
// Every request is signed (see `signedText`), fresh (five minutes) and never replayed (nonces kept
// ten minutes). Rate limits per address and per install. An install is released after STALE_DAYS
// without a heartbeat (any signed register, address, tunnel or heartbeat request counts; Siftshot
// sends one at least daily while its phone library is on), and the daily cleanup (`scheduled`)
// removes its records, tunnel and tunnel CNAME: the same `removeInstall` as `DELETE /v1/install`.

export interface RateLimit {
  limit(o: { key: string }): Promise<{ success: boolean }>;
}

export interface Env {
  /** The zone ("zackdesign.biz") and its id (wrangler.toml vars). */
  ZONE: string;
  ZONE_ID: string;
  /** Secret: a Cloudflare API token with Zone · DNS · Edit on ZONE only. */
  CF_API_TOKEN: string;
  /** install:<id> → {key, created, seen} (expires STALE_DAYS after the last heartbeat);
   * nonce:<id>:<nonce> → 1; forgot:<id> → the key of an install forgotten lately (a retried
   * `DELETE /v1/install` is still signed by it, and answers 200). */
  INSTALLS: KVNamespace;
  PER_IP: RateLimit;
  PER_INSTALL: RateLimit;
  /** Tests only: another Cloudflare API address. */
  CF_API?: string;
  /** Tunnel mode: the account that owns the tunnels (wrangler.toml var). Unset: tunnel mode is off. */
  ACCOUNT_ID?: string;
  /** Secret: Account · Cloudflare Tunnel · Edit on ACCOUNT_ID and Zone · DNS · Edit on ZONE. Unset: tunnel mode is off. */
  CF_TUNNEL_TOKEN?: string;
  /** Install ids that may have a tunnel, comma-separated ("*": every registered install). A tunnel
   * name is public and serves whatever its connector serves, so it's given out by hand. */
  TUNNEL_INSTALLS?: string;
}

const CF_API = "https://api.cloudflare.com/client/v4";
/** An install with no heartbeat (no signed register, address, tunnel or heartbeat request) for this
 * long is released: its KV entry expires and the daily cleanup removes its records and tunnel.
 * Counted from the last heartbeat, never from registration. Owner's choice (was 90). */
export const STALE_DAYS = 30;
const DAY = 86_400;
const SKEW = 300;
const TTL = 60;
const MAX_BODY = 4096;
/** Install ids: 8 of Siftshot's letters (lowercase base32 without l and o). */
const ID = /^[a-km-np-z2-9]{8}$/;
const NONCE = /^[A-Za-z0-9_-]{16,64}$/;
/** A DNS-01 value: base64url of a SHA-256. */
const TXT_VALUE = /^[A-Za-z0-9_-]{43}$/;

type Install = { key: string; created: number; seen: number };

class Refusal extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

const json = (v: unknown, status = 200) =>
  new Response(JSON.stringify(v), { status, headers: { "content-type": "application/json", "cache-control": "no-store" } });

export function hostOf(env: Env, id: string): string {
  return `${id}.siftshot.${env.ZONE}`;
}

/** What gets signed; Siftshot's `mobile::broker::signed_text` builds the same. */
export async function signedText(method: string, path: string, id: string, time: number, nonce: string, body: Uint8Array): Promise<string> {
  const h = new Uint8Array(await crypto.subtle.digest("SHA-256", body));
  const hex = [...h].map((b) => b.toString(16).padStart(2, "0")).join("");
  return `${method}\n${path}\n${id}\n${time}\n${nonce}\n${hex}`;
}

export function b64urlDecode(s: string): Uint8Array {
  const pad = s.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((s.length + 3) % 4);
  const bin = atob(pad);
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}

async function verify(keyB64: string, sigB64: string, text: string): Promise<boolean> {
  try {
    const raw = b64urlDecode(keyB64);
    if (raw.length !== 65 || raw[0] !== 4) return false;
    const key = await crypto.subtle.importKey("raw", raw, { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
    return await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, key, b64urlDecode(sigB64), new TextEncoder().encode(text));
  } catch {
    return false;
  }
}

// ---------- addresses ----------

function v4(s: string): number[] | null {
  const p = s.split(".");
  if (p.length !== 4 || !p.every((x) => /^\d{1,3}$/.test(x) && Number(x) <= 255)) return null;
  return p.map(Number);
}

function v6(s: string): number[] | null {
  if (!/^[0-9a-fA-F:]+$/.test(s) || s.split("::").length > 2) return null;
  const [head, tail] = s.includes("::") ? s.split("::") : [s, null];
  const h = head ? head.split(":") : [];
  const t = tail ? tail.split(":") : [];
  const fill = tail === null ? 0 : 8 - h.length - t.length;
  if (fill < 0 || (tail === null && h.length !== 8)) return null;
  const all = [...h, ...Array(fill).fill("0"), ...t];
  if (all.length !== 8 || !all.every((g) => /^[0-9a-fA-F]{1,4}$/.test(g))) return null;
  return all.map((g) => parseInt(g, 16));
}

/** Only addresses of a local network: RFC 1918, CGNAT (100.64/10), link-local, IPv6 ULA and link-local. */
export function privateAddress(ip: string): "A" | "AAAA" | null {
  const a = v4(ip);
  if (a) {
    const ok =
      a[0] === 10 ||
      (a[0] === 172 && a[1] >= 16 && a[1] <= 31) ||
      (a[0] === 192 && a[1] === 168) ||
      (a[0] === 100 && a[1] >= 64 && a[1] <= 127) ||
      (a[0] === 169 && a[1] === 254);
    return ok ? "A" : null;
  }
  const b = v6(ip);
  if (b) {
    const ok = (b[0] & 0xfe00) === 0xfc00 || (b[0] & 0xffc0) === 0xfe80;
    return ok ? "AAAA" : null;
  }
  return null;
}

// ---------- Cloudflare ----------

type DnsRecord = { id: string; type: string; name: string; content: string; proxied?: boolean };

async function cf<T>(env: Env, method: string, path: string, body?: unknown, token = env.CF_API_TOKEN): Promise<T> {
  const r = await fetch(`${env.CF_API ?? CF_API}${path}`, {
    method,
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const v = (await r.json().catch(() => ({}))) as { success?: boolean; result?: T; errors?: { message: string }[] };
  if (!r.ok || !v.success) throw new Refusal(502, `Cloudflare: ${v.errors?.[0]?.message ?? r.status}`);
  return v.result as T;
}

const records = (env: Env, name: string, type: string) =>
  cf<DnsRecord[]>(env, "GET", `/zones/${env.ZONE_ID}/dns_records?type=${type}&name=${encodeURIComponent(name)}&per_page=50`);

/** Make `name`'s `type` records hold exactly `want`. */
async function setRecords(env: Env, id: string, name: string, type: string, want: string[]) {
  const have = await records(env, name, type);
  const spare = have.filter((r) => !want.includes(r.content));
  for (const c of want.filter((c) => !have.some((r) => r.content === c))) {
    const body = { type, name, content: c, ttl: TTL, proxied: false, comment: `siftshot ${id}` };
    const r = spare.shift();
    if (r) await cf(env, "PUT", `/zones/${env.ZONE_ID}/dns_records/${r.id}`, body);
    else await cf(env, "POST", `/zones/${env.ZONE_ID}/dns_records`, body);
  }
  for (const r of spare) await cf(env, "DELETE", `/zones/${env.ZONE_ID}/dns_records/${r.id}`);
}

// ---------- tunnel mode (ADR 0025 addendum) ----------

/** The tunnel's public name: one level under the zone, so the free Universal SSL certificate
 * (`zone` and `*.zone`) covers it at the edge. `<id>.siftshot.<zone>` would have none. */
export function tunnelHostOf(env: Env, id: string): string {
  return `siftshot-${id}.${env.ZONE}`;
}

const tunnelName = (id: string) => `siftshot-${id}`;
/** Names the broker made: `siftshot-<install id>` (never `siftshot-dns`, the broker's own). */
const TUNNEL_NAME = /^siftshot-([a-km-np-z2-9]{8})$/;

type Tunnel = { id: string; name: string; deleted_at?: string | null };

function tunnelsOn(env: Env): { account: string; token: string } | null {
  return env.ACCOUNT_ID && env.CF_TUNNEL_TOKEN ? { account: env.ACCOUNT_ID, token: env.CF_TUNNEL_TOKEN } : null;
}

export function tunnelAllowed(env: Env, id: string): boolean {
  const list = (env.TUNNEL_INSTALLS ?? "").split(",").map((s) => s.trim()).filter(Boolean);
  return list.includes("*") || list.includes(id);
}

/** The install's tunnel, made now if it has none (one per install, found by its name). */
async function ensureTunnel(env: Env, t: { account: string; token: string }, id: string): Promise<Tunnel> {
  const name = tunnelName(id);
  const have = await cf<Tunnel[]>(env, "GET", `/accounts/${t.account}/cfd_tunnel?name=${encodeURIComponent(name)}&is_deleted=false`, undefined, t.token);
  const found = have.find((x) => x.name === name && !x.deleted_at);
  if (found) return found;
  return cf<Tunnel>(env, "POST", `/accounts/${t.account}/cfd_tunnel`, { name, config_src: "cloudflare" }, t.token);
}

/** The tunnel's ingress: its public name to the install's loopback listener, nothing else. */
export function ingress(host: string, port: number) {
  return { config: { ingress: [{ hostname: host, service: `http://127.0.0.1:${port}`, originRequest: {} }, { service: "http_status:404" }] } };
}

/** `host` is exactly one proxied CNAME to the tunnel. Another kind of record there is refused. */
async function setTunnelCname(env: Env, token: string, id: string, host: string, tunnel: string) {
  const content = `${tunnel}.cfargotunnel.com`;
  const all = await cf<DnsRecord[]>(env, "GET", `/zones/${env.ZONE_ID}/dns_records?name=${encodeURIComponent(host)}&per_page=50`, undefined, token);
  if (all.some((r) => r.type !== "CNAME")) throw new Refusal(409, `${host} already has other records`);
  const body = { type: "CNAME", name: host, content, ttl: 1, proxied: true, comment: `siftshot tunnel ${id}` };
  const [first, ...rest] = all;
  if (!first) await cf(env, "POST", `/zones/${env.ZONE_ID}/dns_records`, body, token);
  else if (first.content !== content || first.proxied !== true) await cf(env, "PUT", `/zones/${env.ZONE_ID}/dns_records/${first.id}`, body, token);
  for (const r of rest) await cf(env, "DELETE", `/zones/${env.ZONE_ID}/dns_records/${r.id}`, undefined, token);
}

async function tunnel(env: Env, id: string, port: number) {
  const t = tunnelsOn(env);
  if (!t) throw new Refusal(503, "tunnel mode isn't set up on this broker");
  if (!tunnelAllowed(env, id)) throw new Refusal(403, "tunnel mode isn't enabled for this install");
  const host = tunnelHostOf(env, id);
  const tun = await ensureTunnel(env, t, id);
  await cf(env, "PUT", `/accounts/${t.account}/cfd_tunnel/${tun.id}/configurations`, ingress(host, port), t.token);
  await setTunnelCname(env, t.token, id, host, tun.id);
  const token = await cf<string>(env, "GET", `/accounts/${t.account}/cfd_tunnel/${tun.id}/token`, undefined, t.token);
  return { host, tunnel: tun.id, token };
}

// ---------- removing an install (forget, and the daily cleanup) ----------

/** What `removeInstall` took away. */
export type Removed = { tunnels: number; cnames: number; records: number };

/** The install's tunnel (connections first: a computer may still run its connector) and its
 * proxied CNAME. Nothing without tunnel mode. */
async function removeTunnel(env: Env, id: string, known?: Tunnel[]): Promise<Pick<Removed, "tunnels" | "cnames">> {
  const t = tunnelsOn(env);
  if (!t) return { tunnels: 0, cnames: 0 };
  const name = tunnelName(id);
  const mine = (known ?? (await cf<Tunnel[]>(env, "GET", `/accounts/${t.account}/cfd_tunnel?name=${encodeURIComponent(name)}&is_deleted=false`, undefined, t.token)))
    .filter((x) => x.name === name && !x.deleted_at);
  let tunnels = 0;
  for (const x of mine) {
    await cf(env, "DELETE", `/accounts/${t.account}/cfd_tunnel/${x.id}/connections`, undefined, t.token);
    await cf(env, "DELETE", `/accounts/${t.account}/cfd_tunnel/${x.id}`, undefined, t.token);
    tunnels++;
  }
  const host = tunnelHostOf(env, id);
  const recs = await cf<DnsRecord[]>(env, "GET", `/zones/${env.ZONE_ID}/dns_records?type=CNAME&name=${encodeURIComponent(host)}&per_page=50`, undefined, t.token);
  let cnames = 0;
  for (const r of recs.filter((r) => r.name === host && r.content.endsWith(".cfargotunnel.com"))) {
    await cf(env, "DELETE", `/zones/${env.ZONE_ID}/dns_records/${r.id}`, undefined, t.token);
    cnames++;
  }
  return { tunnels, cnames };
}

/** The install's LAN name: its A and AAAA records and any `_acme-challenge` TXT. */
async function removeLan(env: Env, id: string): Promise<number> {
  const host = hostOf(env, id);
  let n = 0;
  for (const [name, type] of [[host, "A"], [host, "AAAA"], [`_acme-challenge.${host}`, "TXT"]]) {
    for (const r of await records(env, name, type)) {
      if (r.name !== name) continue;
      await cf(env, "DELETE", `/zones/${env.ZONE_ID}/dns_records/${r.id}`);
      n++;
    }
  }
  return n;
}

/** Everything Cloudflare holds for install `id`, and nothing of any other install's. Its KV entry
 * is the caller's to drop (the cleanup only reaches installs whose entry already expired). */
export async function removeInstall(env: Env, id: string): Promise<Removed> {
  const { tunnels, cnames } = await removeTunnel(env, id);
  return { tunnels, cnames, records: await removeLan(env, id) };
}

const released = async (env: Env, id: string) => !(await env.INSTALLS.get(`install:${id}`));

/** Remove the tunnels and tunnel CNAMEs of installs released after STALE_DAYS without a heartbeat. */
export async function cleanupTunnels(env: Env): Promise<number> {
  const t = tunnelsOn(env);
  if (!t) return 0;
  const tunnels: Tunnel[] = [];
  for (let page = 1; page <= 50; page++) {
    const got = await cf<Tunnel[]>(env, "GET", `/accounts/${t.account}/cfd_tunnel?is_deleted=false&per_page=100&page=${page}`, undefined, t.token);
    tunnels.push(...got);
    if (got.length < 100) break;
  }
  const ids = new Set<string>();
  for (const x of tunnels) {
    const m = x.name.match(TUNNEL_NAME);
    if (m && !x.deleted_at) ids.add(m[1]);
  }
  const names = await cf<DnsRecord[]>(env, "GET", `/zones/${env.ZONE_ID}/dns_records?type=CNAME&per_page=5000&name.startswith=siftshot-`, undefined, t.token);
  for (const r of names) {
    const m = r.name.match(/^siftshot-([a-km-np-z2-9]{8})\./);
    if (m && r.name === tunnelHostOf(env, m[1]) && r.content.endsWith(".cfargotunnel.com")) ids.add(m[1]);
  }
  let removed = 0;
  for (const id of ids) {
    if (!(await released(env, id))) continue;
    const r = await removeTunnel(env, id, tunnels);
    removed += r.tunnels + r.cnames;
  }
  return removed;
}

// ---------- requests ----------

async function authenticate(req: Request, env: Env, body: Uint8Array, path: string, keyFromBody?: string, orForgotten = false) {
  const id = req.headers.get("x-siftshot-id") ?? "";
  const time = Number(req.headers.get("x-siftshot-time") ?? "");
  const nonce = req.headers.get("x-siftshot-nonce") ?? "";
  const sig = req.headers.get("x-siftshot-sig") ?? "";
  if (!ID.test(id) || !NONCE.test(nonce) || !Number.isInteger(time) || !sig) throw new Refusal(401, "unsigned request");
  if (Math.abs(Date.now() / 1000 - time) > SKEW) throw new Refusal(401, "the computer's clock is off by more than five minutes");
  if (!(await env.PER_INSTALL.limit({ key: id })).success) throw new Refusal(429, "too many requests for this install");
  const stored = await env.INSTALLS.get<Install>(`install:${id}`, "json");
  // A forget retried after it went through is still signed by the forgotten key (`forgot:<id>`),
  // but only while no other install has taken the id.
  const forgotten = orForgotten && !stored ? await env.INSTALLS.get(`forgot:${id}`) : null;
  const key = keyFromBody ?? stored?.key ?? forgotten ?? undefined;
  if (!key) throw new Refusal(401, "register first");
  if (!(await verify(key, sig, await signedText(req.method, path, id, time, nonce, body)))) throw new Refusal(401, "bad signature");
  // Signed by the key it brings, but the name is already someone else's (trust on first use).
  if (keyFromBody !== undefined && stored && stored.key !== keyFromBody) throw new Refusal(409, "this name is bound to another key");
  const seenKey = `nonce:${id}:${nonce}`;
  if (await env.INSTALLS.get(seenKey)) throw new Refusal(409, "replayed request");
  await env.INSTALLS.put(seenKey, "1", { expirationTtl: 2 * SKEW });
  return { id, stored, key };
}

async function touch(env: Env, id: string, key: string, created?: number) {
  const now = Math.floor(Date.now() / 1000);
  const v: Install = { key, created: created ?? now, seen: now };
  await env.INSTALLS.put(`install:${id}`, JSON.stringify(v), { expirationTtl: STALE_DAYS * DAY });
}

async function handle(req: Request, env: Env): Promise<Response> {
  const url = new URL(req.url);
  const ip = req.headers.get("cf-connecting-ip") ?? "unknown";
  if (!(await env.PER_IP.limit({ key: ip })).success) throw new Refusal(429, "too many requests from this address");
  const len = Number(req.headers.get("content-length") ?? "0");
  if (len > MAX_BODY) throw new Refusal(413, "too large");
  const body = new Uint8Array(await req.arrayBuffer());
  if (body.length > MAX_BODY) throw new Refusal(413, "too large");
  let data: Record<string, unknown> = {};
  try {
    data = body.length ? JSON.parse(new TextDecoder().decode(body)) : {};
  } catch {
    throw new Refusal(400, "send JSON");
  }
  const route = `${req.method} ${url.pathname}`;
  switch (route) {
    case "POST /v1/register": {
      const key = typeof data.key === "string" ? data.key : "";
      if (data.id !== req.headers.get("x-siftshot-id")) throw new Refusal(400, "id mismatch");
      // `data.proof`: a later Nexxara sign-in check goes here (ADR 0025); not required today.
      const { id, stored } = await authenticate(req, env, body, url.pathname, key);
      await touch(env, id, key, stored?.created);
      return json({ host: hostOf(env, id) });
    }
    case "PUT /v1/address": {
      const { id, stored, key } = await authenticate(req, env, body, url.pathname);
      const ips = Array.isArray(data.ips) ? (data.ips as unknown[]).filter((x): x is string => typeof x === "string") : [];
      if (ips.length === 0 || ips.length > 4) throw new Refusal(400, "send one to four addresses");
      const a: string[] = [];
      const aaaa: string[] = [];
      for (const ip of ips) {
        const kind = privateAddress(ip);
        if (!kind) throw new Refusal(400, `${ip} isn't a local network address`);
        (kind === "A" ? a : aaaa).push(ip);
      }
      const host = hostOf(env, id);
      await setRecords(env, id, host, "A", a);
      await setRecords(env, id, host, "AAAA", aaaa);
      await touch(env, id, key, stored?.created);
      return json({ host, a, aaaa });
    }
    case "PUT /v1/txt": {
      const { id } = await authenticate(req, env, body, url.pathname);
      const value = typeof data.value === "string" ? data.value : "";
      if (!TXT_VALUE.test(value)) throw new Refusal(400, "not a DNS-01 value");
      const name = `_acme-challenge.${hostOf(env, id)}`;
      const have = await records(env, name, "TXT");
      if (have.length >= 4) throw new Refusal(429, "clear the old challenge values first");
      await cf(env, "POST", `/zones/${env.ZONE_ID}/dns_records`, { type: "TXT", name, content: `"${value}"`, ttl: TTL, comment: `siftshot ${id}` });
      return json({ name });
    }
    case "DELETE /v1/txt": {
      const { id } = await authenticate(req, env, body, url.pathname);
      const name = `_acme-challenge.${hostOf(env, id)}`;
      for (const r of await records(env, name, "TXT")) await cf(env, "DELETE", `/zones/${env.ZONE_ID}/dns_records/${r.id}`);
      return json({ name });
    }
    case "POST /v1/tunnel": {
      const { id, stored, key } = await authenticate(req, env, body, url.pathname);
      const port = data.port;
      if (typeof port !== "number" || !Number.isInteger(port) || port < 1024 || port > 65535) throw new Refusal(400, "send the loopback port (1024-65535)");
      const r = await tunnel(env, id, port);
      await touch(env, id, key, stored?.created);
      return json(r);
    }
    case "POST /v1/heartbeat": {
      // Still in use: the entry lives STALE_DAYS from now.
      const { id, stored, key } = await authenticate(req, env, body, url.pathname);
      await touch(env, id, key, stored?.created);
      return json({ host: hostOf(env, id), released_after_days: STALE_DAYS });
    }
    case "DELETE /v1/install": {
      const { id, stored, key } = await authenticate(req, env, body, url.pathname, undefined, true);
      // Cloudflare first: if it fails half way, the install is still registered and asks again.
      const removed = await removeInstall(env, id);
      if (stored) {
        await env.INSTALLS.put(`forgot:${id}`, key, { expirationTtl: STALE_DAYS * DAY });
        await env.INSTALLS.delete(`install:${id}`);
      }
      return json({ id, removed, forgotten: true });
    }
    default:
      throw new Refusal(404, "not found");
  }
}

/** Remove the LAN records (A/AAAA, `_acme-challenge` TXT) of installs released after STALE_DAYS
 * without a heartbeat. */
export async function cleanup(env: Env): Promise<number> {
  const all = await cf<DnsRecord[]>(env, "GET", `/zones/${env.ZONE_ID}/dns_records?per_page=5000&name.endswith=${encodeURIComponent(`.siftshot.${env.ZONE}`)}`);
  const ids = new Set<string>();
  for (const r of all) {
    const m = r.name.match(/^(?:_acme-challenge\.)?([a-km-np-z2-9]{8})\.siftshot\./);
    if (m && ["A", "AAAA", "TXT"].includes(r.type)) ids.add(m[1]);
  }
  let removed = 0;
  for (const id of ids) if (await released(env, id)) removed += await removeLan(env, id);
  return removed;
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    try {
      return await handle(req, env);
    } catch (e) {
      if (e instanceof Refusal) return json({ error: e.message }, e.status);
      return json({ error: "internal error" }, 500);
    }
  },
  async scheduled(_c: ScheduledController, env: Env, ctx: ExecutionContext) {
    ctx.waitUntil(Promise.all([cleanup(env), cleanupTunnels(env)]).then(() => undefined));
  },
} satisfies ExportedHandler<Env>;
