// The phone library's calls to the computer (src/mobile/api.rs). The token is this phone's alone,
// kept in this app's storage and sent only as a bearer header to the same origin. Never cached:
// the service worker leaves /api/ alone, and the thumbnails it keeps are dropped whenever the
// pairing changes (paired again, revoked, forgotten), so nothing of one pairing outlives it.
import { normaliseCode } from "./logic";

const KEY = "shotseer.token";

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

/** Drop the thumbnails the service worker kept (they belong to the pairing that fetched them). */
export async function dropKept(): Promise<void> {
  try {
    for (const k of await caches.keys()) if (k.startsWith("shotseer-thumbs")) await caches.delete(k);
  } catch {
    /* no Cache Storage (an old browser, a private window): nothing kept */
  }
}

function setToken(t: string | null) {
  void dropKept();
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
    throw new Offline("Can't reach the computer. Is Shotseer open, and is this phone on the same Wi-Fi?");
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

const p = (picks: boolean) => (picks ? "&picks=1" : "");
export const me = () => call<Me>("/api/me");
export const days = (picks: boolean) => call<Day[]>(`/api/days?x=1${p(picks)}`);
export const day = (id: string, picks: boolean) => call<{ name: string; shots: Shot[] }>(`/api/day?id=${encodeURIComponent(id)}${p(picks)}`);
export const collections = () => call<{ id: string; name: string }[]>("/api/collections");
export const collection = (id: string, picks: boolean) =>
  call<{ name: string; shots: Shot[] }>(`/api/collection?id=${encodeURIComponent(id)}${p(picks)}`);
export const search = (q: string, picks: boolean) => call<{ shots: Shot[] }>(`/api/search?q=${encodeURIComponent(q)}${p(picks)}`);

/** The timeline's layout: each day with shots, newest first, and how many (picks only: picks). */
export interface TimelineDays {
  version: string;
  days: [string, number][];
  total: number;
}
/** A page of the timeline: one entry per position (null: gone from the computer since). */
export interface TimelinePage {
  version: string;
  shots: (Shot | null)[];
  next: string | null;
}
export const timelineDays = (picks: boolean) => call<TimelineDays>(`/api/timeline/days?x=1${p(picks)}`);
export const timeline = (picks: boolean, from: { at?: string; after?: string }, limit = 120) => {
  const q = from.after ? `after=${encodeURIComponent(from.after)}` : from.at ? `at=${encodeURIComponent(from.at)}` : "";
  return call<TimelinePage>(`/api/timeline?limit=${limit}&${q}${p(picks)}`);
};
export const photo = (id: string) => call<Record<string, unknown>>(`/api/photo?id=${encodeURIComponent(id)}`);
