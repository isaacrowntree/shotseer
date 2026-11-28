// Commands and events are generated from Rust (./bindings: `commands`, `events`); this adds what isn't a command.
import { convertFileSrc } from "@tauri-apps/api/core";

/** `p`: the thumbnail server's lane (stream H): "view" the loupe's frame, "pre" its prefetch; by default sizes of
 *  1280 px and up count as "view", smaller as grid tiles. `r`: a retry after the server cancelled the request. */
export const thumbUrl = (path: string, w = 480, p?: "view" | "pre", r = 0) =>
  `${convertFileSrc(path, "thumb")}?w=${w}${p ? `&p=${p}` : ""}${r ? `&r=${r}` : ""}`;

/** ADR 0022: a map tile through the app's `tile://` cache (404 while Settings › Map tiles is off). */
export const tileUrl = (z: number, x: number, y: number) => convertFileSrc(`${z}/${x}/${y}`, "tile");
