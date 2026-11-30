// Handing pictures and clips to the phone's share sheet (Web Share Level 2: `navigator.share({ files })`,
// which iOS allows only on HTTPS and only straight after a tap). Files are fetched ahead of the tap
// (when a photo opens, or when it's selected) so the tap can share at once.
import type { Shot } from "./api";
import { type ShareOptions, canShareFiles, mimeOf, shareUrl } from "./logic";

const ready = new Map<string, Promise<File>>();

function key(s: Shot, o: ShareOptions) {
  return shareUrl(s.share, s.video, o);
}

/** Start fetching `s` as a file with `o` (once; kept for later taps). */
export function prepare(s: Shot, o: ShareOptions): Promise<File> {
  const k = key(s, o);
  let p = ready.get(k);
  if (!p) {
    p = fetch(k).then(async (r) => {
      if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error ?? `The computer answered ${r.status}`);
      const blob = await r.blob();
      return new File([blob], s.file, { type: blob.type || mimeOf(s.file) });
    });
    p.catch(() => ready.delete(k));
    ready.set(k, p);
    // Keep only the last few in memory (full-size pictures are big).
    while (ready.size > 12) ready.delete(ready.keys().next().value as string);
  }
  return p;
}

/** Is it fetched already (the tap can share at once)? */
export async function isReady(s: Shot, o: ShareOptions): Promise<boolean> {
  const p = ready.get(key(s, o));
  if (!p) return false;
  return Promise.race([p.then(() => true, () => false), new Promise<boolean>((r) => setTimeout(() => r(false), 0))]);
}

export type Shared = "shared" | "cancelled" | "unsupported" | "again";

/** Share `files`. "again": the browser wanted a fresh tap (the files took too long to arrive). */
export async function share(files: File[]): Promise<Shared> {
  if (!canShareFiles(navigator, files)) return "unsupported";
  try {
    await navigator.share({ files });
    return "shared";
  } catch (e) {
    const name = (e as DOMException)?.name;
    if (name === "AbortError") return "cancelled";
    if (name === "NotAllowedError") return "again";
    throw e;
  }
}
