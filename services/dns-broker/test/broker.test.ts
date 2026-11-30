// The broker against an in-memory KV, rate limiters and a fake Cloudflare DNS API. Run with
// `npm test` in this folder (Node's WebCrypto stands in for the Workers runtime's).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import worker, { type Env, STALE_DAYS, b64urlDecode, cleanup, cleanupTunnels, privateAddress, signedText } from "../src/index";

type Rec = { id: string; type: string; name: string; content: string; comment?: string; proxied?: boolean };
type Tun = { id: string; name: string; config_src: string; config?: unknown; connections: number; deleted_at: string | null };

class FakeKV {
  m = new Map<string, { v: string; until?: number }>();
  async get(k: string, type?: "json") {
    const e = this.m.get(k);
    if (!e || (e.until && e.until < Date.now())) return null;
    return type === "json" ? JSON.parse(e.v) : e.v;
  }
  async put(k: string, v: string, o?: { expirationTtl?: number }) {
    this.m.set(k, { v, until: o?.expirationTtl ? Date.now() + o.expirationTtl * 1000 : undefined });
  }
  async delete(k: string) {
    this.m.delete(k);
  }
}

class Limiter {
  n = new Map<string, number>();
  constructor(private max: number) {}
  async limit({ key }: { key: string }) {
    const c = (this.n.get(key) ?? 0) + 1;
    this.n.set(key, c);
    return { success: c <= this.max };
  }
}

let dns: Rec[] = [];
let tunnels: Tun[] = [];
let next = 0;
let calls: { method: string; url: string; auth: string | null }[] = [];

function fakeTunnels(url: URL, method: string, body: Record<string, unknown> | undefined): unknown {
  const m = url.pathname.match(/\/accounts\/acc123\/cfd_tunnel(?:\/([^/]+))?(?:\/(configurations|token|connections))?$/);
  if (!m) return undefined;
  const [, id, sub] = m;
  if (!id && method === "GET") {
    const name = url.searchParams.get("name");
    const live = tunnels.filter((t) => !t.deleted_at && (!name || t.name === name));
    const per = Number(url.searchParams.get("per_page") ?? "20");
    const page = Number(url.searchParams.get("page") ?? "1");
    return live.slice((page - 1) * per, page * per);
  }
  if (!id && method === "POST") {
    const t: Tun = { id: `00000000-0000-4000-8000-${String(++next).padStart(12, "0")}`, name: String(body!.name), config_src: String(body!.config_src), connections: 0, deleted_at: null };
    tunnels.push(t);
    return t;
  }
  const t = tunnels.find((x) => x.id === id && !x.deleted_at);
  if (!t) return null;
  if (sub === "configurations" && method === "PUT") return (t.config = body!.config), t;
  if (sub === "token" && method === "GET") return `token-for-${t.id}`;
  if (sub === "connections" && method === "DELETE") return (t.connections = 0), t;
  if (!sub && method === "DELETE") {
    if (t.connections) return null; // Cloudflare refuses a tunnel that still has connectors
    t.deleted_at = "now";
    return t;
  }
  return null;
}

function fakeCloudflare(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = new URL(String(input));
  const method = init?.method ?? "GET";
  calls.push({ method, url: url.toString(), auth: new Headers(init?.headers).get("authorization") });
  const ok = (result: unknown) => Promise.resolve(new Response(JSON.stringify({ success: true, result }), { status: 200 }));
  const no = () => Promise.resolve(new Response(JSON.stringify({ success: false, errors: [{ message: "no" }] }), { status: 404 }));
  const body = init?.body ? JSON.parse(String(init.body)) : undefined;
  if (url.pathname.includes("/accounts/")) {
    const r = fakeTunnels(url, method, body);
    return r === undefined || r === null ? no() : ok(r);
  }
  const m = url.pathname.match(/\/zones\/zone123\/dns_records(?:\/(.+))?$/);
  if (!m) return no();
  if (method === "GET") {
    const type = url.searchParams.get("type");
    const name = url.searchParams.get("name");
    const ends = url.searchParams.get("name.endswith");
    const starts = url.searchParams.get("name.startswith");
    return ok(
      dns.filter((r) => (!type || r.type === type) && (!name || r.name === name) && (!ends || r.name.endsWith(ends)) && (!starts || r.name.startsWith(starts))),
    );
  }
  if (method === "POST") {
    const r = { id: `r${++next}`, ...body };
    dns.push(r);
    return ok(r);
  }
  if (method === "PUT") {
    const r = dns.find((x) => x.id === m[1])!;
    Object.assign(r, body);
    return ok(r);
  }
  dns = dns.filter((x) => x.id !== m[1]);
  return ok({ id: m[1] });
}

afterEach(() => {
  vi.useRealTimers();
});

let env: Env & { INSTALLS: FakeKV; PER_IP: Limiter; PER_INSTALL: Limiter };

beforeEach(() => {
  dns = [];
  tunnels = [];
  next = 0;
  calls = [];
  vi.stubGlobal("fetch", vi.fn(fakeCloudflare));
  env = {
    ZONE: "zackdesign.biz",
    ZONE_ID: "zone123",
    CF_API_TOKEN: "secret-token",
    CF_API: "https://cf.test/client/v4",
    ACCOUNT_ID: "acc123",
    CF_TUNNEL_TOKEN: "tunnel-token",
    TUNNEL_INSTALLS: "k3j9x2qa, abcdefgh",
    INSTALLS: new FakeKV(),
    PER_IP: new Limiter(1000),
    PER_INSTALL: new Limiter(1000),
  } as never;
});

const enc = (b: ArrayBuffer | Uint8Array) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");

async function install(id = "k3j9x2qa") {
  const pair = (await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const key = enc((await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer);
  let n = 0;
  const salt = Math.random().toString(36).slice(2, 10); // two installs of one id never share nonces
  async function send(method: string, path: string, data: unknown, o: { time?: number; nonce?: string; id?: string; sign?: CryptoKey } = {}) {
    const body = new TextEncoder().encode(JSON.stringify(data));
    const time = o.time ?? Math.floor(Date.now() / 1000);
    const nonce = o.nonce ?? `nonce-${id}-${salt}-${++n}-aaaaaaaaaa`;
    const sid = o.id ?? id;
    const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, o.sign ?? pair.privateKey, new TextEncoder().encode(await signedText(method, path, sid, time, nonce, body)));
    const req = new Request(`https://broker.test${path}`, {
      method,
      body,
      headers: { "x-siftshot-id": sid, "x-siftshot-time": String(time), "x-siftshot-nonce": nonce, "x-siftshot-sig": enc(sig), "cf-connecting-ip": "203.0.113.9" },
    });
    const r = await worker.fetch(req, env);
    return { status: r.status, body: (await r.json()) as Record<string, unknown> };
  }
  return { id, key, pair, send, register: () => send("POST", "/v1/register", { id, key }) };
}

describe("registration", () => {
  it("binds an id to the first key and refuses another", async () => {
    const a = await install();
    expect((await a.register()).body).toEqual({ host: "k3j9x2qa.siftshot.zackdesign.biz" });
    expect((await a.register()).status).toBe(200); // again: a check
    const b = await install();
    const r = await b.register();
    expect(r.status).toBe(409);
    expect(r.body.error).toMatch(/another key/);
  });

  it("refuses bad ids, signatures, stale times and replays", async () => {
    const a = await install("BADID");
    expect((await a.register()).status).toBe(401);
    const c = await install();
    const other = await install();
    expect((await c.send("POST", "/v1/register", { id: c.id, key: c.key }, { sign: other.pair.privateKey })).status).toBe(401);
    expect((await c.send("POST", "/v1/register", { id: c.id, key: c.key }, { time: Math.floor(Date.now() / 1000) - 3600 })).status).toBe(401);
    expect((await c.send("POST", "/v1/register", { id: c.id, key: c.key }, { nonce: "same-nonce-0000000" })).status).toBe(200);
    expect((await c.send("POST", "/v1/register", { id: c.id, key: c.key }, { nonce: "same-nonce-0000000" })).status).toBe(409);
    // Unregistered installs can do nothing else.
    const d = await install("abcdefgh");
    expect((await d.send("PUT", "/v1/address", { ips: ["192.168.1.2"] })).status).toBe(401);
  });

  it("verifies a signature made by Siftshot (ring, P-256, fixed-length)", async () => {
    // From `cargo test --lib mobile::broker::vector -- --ignored --nocapture`.
    const key = "BP0JWM0nC0qplni8ZDtkEN-s4TSYgK5THd6MNuraCe94b2bM0xYk8psDwkKnNnqekZRnr6Povh0n4jMrklBxjOU";
    const sig = "J4C0dZKIA1twp7vYWFT7RjebendJ57IvlmLuhvWuIAn2lf0RCJNA30oqU7z1SSVNEW4K0vma5HhM6YGrRZSBqA";
    const text = await signedText("PUT", "/v1/address", "k3j9x2qa", 1_790_000_000, "AAAAAAAAAAAAAAAAAAAAAA", new TextEncoder().encode('{"ips":["192.168.1.20"]}'));
    const k = await crypto.subtle.importKey("raw", b64urlDecode(key), { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
    expect(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, k, b64urlDecode(sig), new TextEncoder().encode(text))).toBe(true);
  });
});

describe("addresses", () => {
  it("points only its own name, only at local addresses", async () => {
    const a = await install();
    await a.register();
    expect((await a.send("PUT", "/v1/address", { ips: ["192.168.1.20", "fd00::5"] })).status).toBe(200);
    expect(dns.map((r) => [r.type, r.name, r.content])).toEqual([
      ["A", "k3j9x2qa.siftshot.zackdesign.biz", "192.168.1.20"],
      ["AAAA", "k3j9x2qa.siftshot.zackdesign.biz", "fd00::5"],
    ]);
    // A new address replaces the old.
    await a.send("PUT", "/v1/address", { ips: ["10.0.0.7"] });
    expect(dns.map((r) => r.content)).toEqual(["10.0.0.7"]);
    for (const bad of ["8.8.8.8", "1.1.1.1", "2606:4700::1111", "172.32.0.1", "not-an-ip", "192.168.1.300"]) {
      const r = await a.send("PUT", "/v1/address", { ips: [bad] });
      expect(r.status, bad).toBe(400);
    }
    expect(dns.map((r) => r.content)).toEqual(["10.0.0.7"]);
    // The token goes only to Cloudflare's API, as a bearer.
    expect(calls.every((c) => c.url.startsWith("https://cf.test/") && c.auth === "Bearer secret-token")).toBe(true);
  });

  it("another install can't move this one's name", async () => {
    const a = await install();
    await a.register();
    const b = await install();
    const r = await b.send("PUT", "/v1/address", { ips: ["192.168.1.66"] });
    expect(r.status).toBe(401);
    expect(dns).toEqual([]);
  });

  it("knows the private ranges", () => {
    for (const ok of ["10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.0.1", "100.64.0.1", "169.254.1.1"]) expect(privateAddress(ok)).toBe("A");
    for (const ok of ["fd12:3456::1", "fe80::1", "fc00::"]) expect(privateAddress(ok)).toBe("AAAA");
    for (const bad of ["11.0.0.1", "100.128.0.1", "::1", "2001:db8::1", "::ffff:8.8.8.8", "1:2:3:4:5:6:7:8:9"]) expect(privateAddress(bad)).toBeNull();
  });
});

describe("challenge records", () => {
  it("adds and clears only its own _acme-challenge", async () => {
    const a = await install();
    await a.register();
    const value = "x".repeat(43);
    expect((await a.send("PUT", "/v1/txt", { value })).status).toBe(200);
    expect(dns).toEqual([expect.objectContaining({ type: "TXT", name: "_acme-challenge.k3j9x2qa.siftshot.zackdesign.biz", content: `"${value}"` })]);
    expect((await a.send("PUT", "/v1/txt", { value: "not valid" })).status).toBe(400);
    expect((await a.send("DELETE", "/v1/txt", {})).status).toBe(200);
    expect(dns).toEqual([]);
  });
});

describe("limits and cleanup", () => {
  it("rate-limits per address and per install", async () => {
    env.PER_INSTALL = new Limiter(2);
    const a = await install();
    expect((await a.register()).status).toBe(200);
    expect((await a.register()).status).toBe(200);
    expect((await a.register()).status).toBe(429);
    env.PER_IP = new Limiter(0);
    expect((await a.register()).status).toBe(429);
  });

  it("removes the records of released names", async () => {
    const a = await install();
    await a.register();
    await a.send("PUT", "/v1/address", { ips: ["192.168.1.20"] });
    dns.push({ id: "old", type: "A", name: "zzzzzzzz.siftshot.zackdesign.biz", content: "192.168.9.9" });
    dns.push({ id: "keep", type: "A", name: "www.zackdesign.biz", content: "203.0.113.1" });
    expect(await cleanup(env)).toBe(1);
    expect(dns.map((r) => r.id).sort()).toEqual(["keep", "r1"]);
  });

  it("refuses big bodies and unknown routes", async () => {
    const r = await worker.fetch(new Request("https://broker.test/v1/address", { method: "PUT", body: "x".repeat(5000) }), env);
    expect(r.status).toBe(413);
    expect((await worker.fetch(new Request("https://broker.test/"), env)).status).toBe(404);
  });
});

describe("tunnel mode", () => {
  const HOST = "siftshot-k3j9x2qa.zackdesign.biz";

  it("makes one tunnel per install, its ingress, a proxied CNAME, and returns the connector token", async () => {
    const a = await install();
    await a.register();
    const r = await a.send("POST", "/v1/tunnel", { port: 47823 });
    expect(r.status, JSON.stringify(r.body)).toBe(200);
    expect(tunnels).toHaveLength(1);
    const t = tunnels[0];
    expect(t).toMatchObject({ name: "siftshot-k3j9x2qa", config_src: "cloudflare" });
    expect(r.body).toEqual({ host: HOST, tunnel: t.id, token: `token-for-${t.id}` });
    // Ingress: the public name to the install's loopback listener, everything else 404.
    expect(t.config).toEqual({
      ingress: [{ hostname: HOST, service: "http://127.0.0.1:47823", originRequest: {} }, { service: "http_status:404" }],
    });
    // One level under the zone (Universal SSL covers *.zackdesign.biz), proxied through Cloudflare.
    expect(dns).toEqual([expect.objectContaining({ type: "CNAME", name: HOST, content: `${t.id}.cfargotunnel.com`, proxied: true })]);
    // Tunnel calls use the tunnel token; it goes only to Cloudflare's API.
    const tunnelCalls = calls.filter((c) => c.url.includes("/accounts/") || c.url.includes("CNAME") || c.url.includes(encodeURIComponent(HOST)));
    expect(tunnelCalls.length).toBeGreaterThan(0);
    expect(tunnelCalls.every((c) => c.url.startsWith("https://cf.test/") && c.auth === "Bearer tunnel-token")).toBe(true);
  });

  it("is idempotent: asking again returns the same tunnel and record, a new port moves the ingress", async () => {
    const a = await install();
    await a.register();
    const first = await a.send("POST", "/v1/tunnel", { port: 47823 });
    const again = await a.send("POST", "/v1/tunnel", { port: 47823 });
    expect(again.body).toEqual(first.body);
    expect(tunnels).toHaveLength(1);
    expect(dns).toHaveLength(1);
    await a.send("POST", "/v1/tunnel", { port: 50000 });
    expect(tunnels).toHaveLength(1);
    expect((tunnels[0].config as { ingress: { service: string }[] }).ingress[0].service).toBe("http://127.0.0.1:50000");
    // A record pointing elsewhere (edited by hand) is put back.
    dns[0].content = "elsewhere.example";
    dns[0].proxied = false;
    await a.send("POST", "/v1/tunnel", { port: 50000 });
    expect(dns).toEqual([expect.objectContaining({ content: `${tunnels[0].id}.cfargotunnel.com`, proxied: true })]);
  });

  it("refuses unsigned, unregistered, unlisted installs, bad ports and an unconfigured broker", async () => {
    const a = await install();
    expect((await a.send("POST", "/v1/tunnel", { port: 47823 })).status).toBe(401); // not registered
    await a.register();
    const other = await install();
    expect((await a.send("POST", "/v1/tunnel", { port: 47823 }, { sign: other.pair.privateKey })).status).toBe(401);
    for (const port of [0, 80, 1023, 65536, 47823.5, "47823", null]) expect((await a.send("POST", "/v1/tunnel", { port })).status, String(port)).toBe(400);
    const notListed = await install("zzzzzzzz");
    await notListed.register();
    const r = await notListed.send("POST", "/v1/tunnel", { port: 47823 });
    expect(r.status).toBe(403);
    expect(r.body.error).toMatch(/isn't enabled/);
    env.CF_TUNNEL_TOKEN = undefined;
    expect((await a.send("POST", "/v1/tunnel", { port: 47823 })).status).toBe(503);
    expect(tunnels).toEqual([]);
    expect(dns).toEqual([]);
  });

  it("refuses a name that already holds another kind of record", async () => {
    dns.push({ id: "mine", type: "A", name: HOST, content: "203.0.113.5" });
    const a = await install();
    await a.register();
    expect((await a.send("POST", "/v1/tunnel", { port: 47823 })).status).toBe(409);
    expect(dns.map((r) => r.id)).toEqual(["mine"]);
  });

  it("\"*\" lets every registered install have one", async () => {
    env.TUNNEL_INSTALLS = "*";
    const a = await install("zzzzzzzz");
    await a.register();
    expect((await a.send("POST", "/v1/tunnel", { port: 47823 })).status).toBe(200);
  });

  it("cleanup removes released installs' tunnels (connections first) and CNAMEs, nothing else", async () => {
    const a = await install();
    await a.register();
    await a.send("POST", "/v1/tunnel", { port: 47823 });
    const b = await install("abcdefgh");
    await b.register();
    await b.send("POST", "/v1/tunnel", { port: 47823 });
    tunnels.find((t) => t.name === "siftshot-abcdefgh")!.connections = 2; // its computer still runs it
    // b's name is released (STALE_DAYS without a heartbeat: its KV entry expired).
    env.INSTALLS.m.delete("install:abcdefgh");
    // Not ours: the broker's own name, a hand-made tunnel, another CNAME.
    tunnels.push({ id: "hand", name: "my-tunnel", config_src: "cloudflare", connections: 0, deleted_at: null });
    tunnels.push({ id: "broker", name: "siftshot-dns", config_src: "cloudflare", connections: 0, deleted_at: null });
    dns.push({ id: "dnsname", type: "CNAME", name: "siftshot-dns.zackdesign.biz", content: "x.cfargotunnel.com" });
    dns.push({ id: "www", type: "CNAME", name: "siftshot-zzzzzzzz.zackdesign.biz.evil.example", content: "y.cfargotunnel.com" });
    expect(await cleanupTunnels(env)).toBe(2);
    expect(tunnels.filter((t) => !t.deleted_at).map((t) => t.name).sort()).toEqual(["my-tunnel", "siftshot-dns", "siftshot-k3j9x2qa"]);
    expect(dns.map((r) => r.name).sort()).toEqual(["siftshot-dns.zackdesign.biz", HOST, "siftshot-zzzzzzzz.zackdesign.biz.evil.example"]);
    // The LAN cleanup leaves tunnel CNAMEs alone, and a broker without tunnel mode cleans no tunnels.
    expect(await cleanup(env)).toBe(0);
    env.CF_TUNNEL_TOKEN = undefined;
    expect(await cleanupTunnels(env)).toBe(0);
  });

  it("cleanup pages through many tunnels", async () => {
    for (let i = 0; i < 230; i++) tunnels.push({ id: `t${i}`, name: `other-${i}`, config_src: "cloudflare", connections: 0, deleted_at: null });
    tunnels.push({ id: "last", name: "siftshot-qqqqqqqq", config_src: "cloudflare", connections: 0, deleted_at: null });
    expect(await cleanupTunnels(env)).toBe(1);
    expect(tunnels.find((t) => t.id === "last")!.deleted_at).toBe("now");
  });
});

describe("forget (DELETE /v1/install)", () => {
  const A = "k3j9x2qa";
  const B = "abcdefgh";

  /** Everything an install can have at Cloudflare: tunnel + CNAME, A/AAAA, a challenge TXT. */
  async function full(id: string) {
    const x = await install(id);
    expect((await x.register()).status).toBe(200);
    expect((await x.send("POST", "/v1/tunnel", { port: 47823 })).status).toBe(200);
    expect((await x.send("PUT", "/v1/address", { ips: ["192.168.1.20", "fd00::5"] })).status).toBe(200);
    expect((await x.send("PUT", "/v1/txt", { value: "v".repeat(43) })).status).toBe(200);
    return x;
  }
  const live = () => tunnels.filter((t) => !t.deleted_at).map((t) => t.name).sort();

  it("removes the install's tunnel, CNAME, A/AAAA, TXT and KV entry, and nothing of another install's", async () => {
    const a = await full(A);
    await full(B);
    tunnels.find((t) => t.name === `siftshot-${A}`)!.connections = 2; // cloudflared still running
    expect(dns).toHaveLength(8);
    const r = await a.send("DELETE", "/v1/install", {});
    expect(r.status, JSON.stringify(r.body)).toBe(200);
    expect(r.body).toEqual({ id: A, removed: { tunnels: 1, cnames: 1, records: 3 }, forgotten: true });
    expect(live()).toEqual([`siftshot-${B}`]);
    expect(dns.every((d) => d.name.includes(B))).toBe(true);
    expect(dns).toHaveLength(4);
    expect(await env.INSTALLS.get(`install:${A}`)).toBeNull();
    expect(await env.INSTALLS.get(`install:${B}`)).not.toBeNull();
    // The id is free: another computer may take it now.
    const next = await install(A);
    expect((await next.register()).status).toBe(200);
  });

  it("is idempotent: asked again, 200 with nothing left", async () => {
    const a = await full(A);
    expect((await a.send("DELETE", "/v1/install", {})).status).toBe(200);
    const again = await a.send("DELETE", "/v1/install", {});
    expect(again.status).toBe(200);
    expect(again.body.removed).toEqual({ tunnels: 0, cnames: 0, records: 0 });
    expect(dns).toEqual([]);
    expect(live()).toEqual([]);
    expect(await env.INSTALLS.get(`install:${A}`)).toBeNull();
  });

  it("works without tunnel mode (LAN records only)", async () => {
    const a = await install();
    await a.register();
    await a.send("PUT", "/v1/address", { ips: ["10.0.0.7"] });
    env.CF_TUNNEL_TOKEN = undefined;
    const r = await a.send("DELETE", "/v1/install", {});
    expect(r.body.removed).toEqual({ tunnels: 0, cnames: 0, records: 1 });
    expect(dns).toEqual([]);
  });

  it("refuses unsigned requests, other installs' keys, replays, and the old key once the id is taken again", async () => {
    const a = await full(A);
    const b = await full(B);
    const before = JSON.stringify(dns);
    // Unsigned.
    const r = await worker.fetch(new Request("https://broker.test/v1/install", { method: "DELETE", body: "{}" }), env);
    expect(r.status).toBe(401);
    // B's key signing as A, and B naming A.
    expect((await a.send("DELETE", "/v1/install", {}, { sign: b.pair.privateKey })).status).toBe(401);
    expect((await b.send("DELETE", "/v1/install", {}, { id: A })).status).toBe(401);
    // An id never registered.
    expect((await (await install("zzzzzzzz")).send("DELETE", "/v1/install", {})).status).toBe(401);
    // A replayed nonce.
    expect((await a.send("POST", "/v1/heartbeat", {}, { nonce: "replay-nonce-00000" })).status).toBe(200);
    expect((await a.send("DELETE", "/v1/install", {}, { nonce: "replay-nonce-00000" })).status).toBe(409);
    expect(JSON.stringify(dns)).toBe(before);
    expect(live()).toEqual([`siftshot-${B}`, `siftshot-${A}`]);
    // Forgotten, then taken by another computer: the old key can't remove the new one's records.
    expect((await a.send("DELETE", "/v1/install", {})).status).toBe(200);
    const c = await install(A);
    await c.register();
    await c.send("PUT", "/v1/address", { ips: ["10.0.0.9"] });
    expect((await a.send("DELETE", "/v1/install", {})).status).toBe(401);
    expect(dns.some((d) => d.content === "10.0.0.9")).toBe(true);
  });

  it("is rate-limited like every other route", async () => {
    const a = await install();
    await a.register();
    env.PER_INSTALL = new Limiter(0);
    expect((await a.send("DELETE", "/v1/install", {})).status).toBe(429);
  });
});

describe("released only after STALE_DAYS without a heartbeat", () => {
  const DAY_MS = 86_400_000;
  const advance = (days: number) => vi.setSystemTime(Date.now() + days * DAY_MS);

  it("is 30 days", () => {
    expect(STALE_DAYS).toBe(30);
  });

  it("a heartbeat renews the entry's expiry", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const a = await install();
    await a.register();
    const first = env.INSTALLS.m.get("install:k3j9x2qa")!.until!;
    expect(first - Date.now()).toBe(STALE_DAYS * DAY_MS);
    advance(10);
    const r = await a.send("POST", "/v1/heartbeat", {});
    expect(r.body).toEqual({ host: "k3j9x2qa.siftshot.zackdesign.biz", released_after_days: 30 });
    expect(env.INSTALLS.m.get("install:k3j9x2qa")!.until! - first).toBe(10 * DAY_MS);
    // Registration time is kept: expiry counts from the last heartbeat, not from it.
    const v = JSON.parse(env.INSTALLS.m.get("install:k3j9x2qa")!.v);
    expect(v.seen - v.created).toBe(10 * 86_400);
  });

  it("an install heartbeating daily is kept past 30 days; one that stops is released 30 days later", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const a = await install();
    await a.register();
    await a.send("POST", "/v1/tunnel", { port: 47823 });
    await a.send("PUT", "/v1/address", { ips: ["192.168.1.20"] });
    for (let day = 1; day <= 45; day++) {
      advance(1);
      expect((await a.send("POST", "/v1/heartbeat", {})).status).toBe(200);
      expect(await cleanup(env)).toBe(0);
      expect(await cleanupTunnels(env)).toBe(0);
    }
    expect(dns).toHaveLength(2);
    expect(tunnels.filter((t) => !t.deleted_at)).toHaveLength(1);
    // The library is switched off: no more heartbeats. Day 29: still there.
    advance(29);
    expect(await cleanup(env)).toBe(0);
    expect(await cleanupTunnels(env)).toBe(0);
    // Day 31: released, and the cron takes everything away.
    advance(2);
    expect(await env.INSTALLS.get("install:k3j9x2qa")).toBeNull();
    expect(await cleanup(env)).toBe(1);
    expect(await cleanupTunnels(env)).toBe(2);
    expect(dns).toEqual([]);
    expect(tunnels.filter((t) => !t.deleted_at)).toEqual([]);
  });

  it("a heartbeat needs a registered install", async () => {
    const a = await install();
    expect((await a.send("POST", "/v1/heartbeat", {})).status).toBe(401);
  });
});
