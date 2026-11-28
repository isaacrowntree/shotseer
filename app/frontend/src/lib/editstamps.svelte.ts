// Edit-aware thumbnails (stream D2, PIPE): which edit each shot's pictures are drawn with. Shots arrive
// with `edit_stamp` (`develop::effective_stamp`: Siftshot's edit, else Lightroom's read back); every saved
// edit, whatever saved it (the panel, undo, paste, Remove dust, match), sends `edit-saved` with the shot's
// key file and its new stamp, kept here so every tile, filmstrip and loupe of that shot redraws.
import { SvelteMap } from "svelte/reactivity";
import { events } from "./bindings";

const saved = new SvelteMap<string, string | null>();
let listening = false;

/** The stamp a shot's thumbnails are drawn with now (null: the camera's picture). Keyed like edits:
 *  the RAW of a RAW+JPEG pair (`thumb`), else the photo itself. */
export function stampOf(shot: { thumb: string; view: string; edit_stamp?: string | null }): string | null {
  if (!listening) {
    listening = true;
    events.editSaved.listen(({ payload: [key, stamp] }) => { saved.set(key, stamp); }).catch(() => { listening = false; });
  }
  if (saved.has(shot.thumb)) return saved.get(shot.thumb) ?? null;
  if (saved.has(shot.view)) return saved.get(shot.view) ?? null;
  return shot.edit_stamp ?? null;
}

/** Load `url` off-screen; resolves true once it's decoded (false if it failed). Edited pictures are
 *  shown only when ready, so the camera's picture stays up until then. */
export function preload(url: string): Promise<boolean> {
  return new Promise((done) => {
    const im = new Image();
    im.onload = () => done(true);
    im.onerror = () => done(false);
    im.src = url;
  });
}
