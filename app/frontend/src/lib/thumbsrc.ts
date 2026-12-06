// What a thumbnail request says to the `thumb://` server (src/thumbs.rs, app/src/thumbs.rs), as plain data
// with no imports so node can test it (scripts/thumbs-test.mjs).

/** The server's lane (stream H): "view" the loupe's frame, "pre" its prefetch, "grid" a grid tile, "edit" a
 *  tile drawn again with its edit (after every plain tile). Without one the server goes by size: above
 *  1280 px a loupe picture, else a grid tile. */
export type Lane = "view" | "pre" | "grid" | "edit";

/** The query after `?w=…`: the lane, the retry count (a new address after a cancelled request), the edit stamp. */
export const thumbQuery = (p?: Lane, r = 0, stamp?: string | null) =>
  `${p ? `&p=${p}` : ""}${r ? `&r=${r}` : ""}${stamp ? `&e=${stamp}` : ""}`;

/** A grid tile's rung: the tile's pixels on screen (its width × the screen's density), 400 for small tiles,
 *  1280 for large ones or a Retina screen. */
export const tileRung = (tileW: number, dpr: number) => (tileW * dpr > 520 ? 1280 : 400);

/** A grid tile always names the grid's lane, whatever its size (the owner's report: on a Retina screen every
 *  tile asked for 1280 px with no lane, the server took them for loupe pictures, its 4-place lane overflowed
 *  and the tiles were left as broken images until opened). A tile whose request failed (the server cancels tiles a full lane pushes out, or a day that was left)
 *  asks again after this many ms; null: give up (a file that really can't be drawn). Backing off, so a
 *  retry doesn't land in the same full lane at once. */
export const retryDelay = (tries: number): number | null => (tries < 5 ? 250 * 2 ** tries : null);
