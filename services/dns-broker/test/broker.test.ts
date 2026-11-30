// The broker against an in-memory KV, rate limiters and a fake Cloudflare DNS API. Run with
// `npm test` in this folder (Node's WebCrypto stands in for the Workers runtime's).
import { beforeEach, describe, expect, it, vi } from "vitest";
import worker, { type Env, b64urlDecode, cleanup, privateAddress, signedText } from "../src/index";

type Rec = { id: string; type: string; name: string; content: string; comment?: string };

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
let next = 0;
let calls: { method: string; url: string; auth: string | null }[] = [];

function fakeCloudflare(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = new URL(String(input));
  const method = init?.method ?? "GET";
  calls.push({ method, url: url.toString(), auth: new Headers(init?.headers).get("authorization") });
  const ok = (result: unknown) => Promise.resolve(new Response(JSON.stringify({ success: true, result }), { status: 200 }));
  const m = url.pathname.match(/\/zones\/zone123\/dns_records(?:\/(.+))?$/);
  if (!m) return Promise.resolve(new Response(JSON.stringify({ success: false, errors: [{ message: "no" }] }), { status: 404 }));
  const body = init?.body ? JSON.parse(String(init.body)) : undefined;
  if (method === "GET") {
    const type = url.searchParams.get("type");
    const name = url.searchParams.get("name");
    const ends = url.searchParams.get("name.endswith");
    return ok(dns.filter((r) => (!type || r.type === type) && (!name || r.name === name) && (!ends || r.name.endsWith(ends))));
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

let env: Env & { INSTALLS: FakeKV; PER_IP: Limiter; PER_INSTALL: Limiter };

beforeEach(() => {
  dns = [];
  next = 0;
  calls = [];
  vi.stubGlobal("fetch", vi.fn(fakeCloudflare));
  env = {
    ZONE: "zackdesign.biz",
    ZONE_ID: "zone123",
    CF_API_TOKEN: "secret-token",
    CF_API: "https://cf.test/client/v4",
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
  async function send(method: string, path: string, data: unknown, o: { time?: number; nonce?: string; id?: string; sign?: CryptoKey } = {}) {
    const body = new TextEncoder().encode(JSON.stringify(data));
    const time = o.time ?? Math.floor(Date.now() / 1000);
    const nonce = o.nonce ?? `nonce-${id}-${++n}-aaaaaaaaaa`;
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
