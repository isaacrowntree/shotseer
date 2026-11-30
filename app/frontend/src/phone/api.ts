// The phone library's calls to the computer (src/mobile/api.rs). The token is this phone's alone,
// kept in this app's storage and sent only as a bearer header to the same origin.
import { normaliseCode } from "./logic";

const KEY = "siftshot.token";

export interface Shot {
  id: string;
  name: string;
  video: boolean;
  taken: string;
  flag: string | null;
  rating: number;
  label: string | null;
  edited: boolean;
  aspect: number;
  thumb: string;
  view: string;
  share: string;
  file: string;
  bytes: number;
}
export interface Day {
  id: string;
  name: string;
  shots: number;
  cover: string | null;
  videos: boolean;
}
export interface Me {
  device: { id: string; name: string };
  server: string;
  version: string;
  watermarks: number;
  can_write: boolean;
}

export class Unpaired extends Error {}
export class Offline extends Error {}

export function token(): string | null {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
}

function setToken(t: string | null) {
  try {
    if (t) localStorage.setItem(KEY, t);
    else localStorage.removeItem(KEY);
  } catch {
    /* private mode: paired for this visit only */
  }
}

export function forget() {
  setToken(null);
}

async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
  const t = token();
  let r: Response;
  try {
    r = await fetch(path, { ...init, headers: { ...(init.headers ?? {}), ...(t ? { authorization: `Bearer ${t}` } : {}), "content-type": "application/json" }, cache: "no-store" });
  } catch {
    throw new Offline("Can't reach the computer. Is Siftshot open, and is this phone on the same Wi-Fi?");
  }
  const body = await r.json().catch(() => ({}));
  if (r.status === 401) {
    setToken(null);
    throw new Unpaired(body.error ?? "Pair this phone again");
  }
  if (!r.ok) throw new Error(body.error ?? `The computer answered ${r.status}`);
  return body as T;
}

export async function pair(code: string, name: string): Promise<Me["device"]> {
  const r = await call<{ token: string; device: Me["device"] }>("/api/pair", { method: "POST", body: JSON.stringify({ code: normaliseCode(code), name }) });
  setToken(r.token);
  try {
    await navigator.storage?.persist?.();
  } catch {
    /* best effort */
  }
  return r.device;
}

export const me = () => call<Me>("/api/me");
export const days = () => call<Day[]>("/api/days");
export const day = (id: string) => call<{ name: string; shots: Shot[] }>(`/api/day?id=${encodeURIComponent(id)}`);
export const collections = () => call<{ id: string; name: string }[]>("/api/collections");
export const collection = (id: string) => call<{ name: string; shots: Shot[] }>(`/api/collection?id=${encodeURIComponent(id)}`);
export const search = (q: string) => call<{ shots: Shot[] }>(`/api/search?q=${encodeURIComponent(q)}`);
export const photo = (id: string) => call<Record<string, unknown>>(`/api/photo?id=${encodeURIComponent(id)}`);
