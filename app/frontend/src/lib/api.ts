// Commands and events are generated from Rust (./bindings: `commands`, `events`); this adds what isn't a command.
import { convertFileSrc } from "@tauri-apps/api/core";

/** `p`: the thumbnail server's lane (stream H): "view" the loupe's frame, "pre" its prefetch, "edit" a tile drawn
 *  again with its edit (after every plain tile); by default sizes of 1280 px and up count as "view", smaller as grid
 *  tiles. `r`: a retry after the server cancelled the request. `e`: draw it with the photo's edit (its stamp,
 *  `stampOf` in lib/editstamps.svelte.ts; stream D2). Never for the develop view's WebGL source, which adds the edit itself. */
export const thumbUrl = (path: string, w = 480, p?: "view" | "pre" | "edit", r = 0, stamp?: string | null) =>
  `${convertFileSrc(path, "thumb")}?w=${w}${p ? `&p=${p}` : ""}${r ? `&r=${r}` : ""}${stamp ? `&e=${stamp}` : ""}`;

/** ADR 0023: the Edit view's source picture: a raw developed from its sensor data (the export's
 *  starting point), else the plain picture. */
export const developedUrl = (path: string, w = 2560, merge?: string) => `${thumbUrl(path, w)}&d=1${merge && merge !== "0,0,0,0" ? `&mg=${merge}` : ""}`;
/** ADR 0029: the raw develop's HDR gain plane at the same rung (grey PNG, rawdev's codes; 404 for none). */
export const gainUrl = (path: string, w = 2560, merge?: string) => `${developedUrl(path, w, merge)}&g=1`;

/** ADR 0022: a map tile through the app's `tile://` cache (404 while Settings › Map tiles is off). */
export const tileUrl = (z: number, x: number, y: number) => convertFileSrc(`${z}/${x}/${y}`, "tile");
