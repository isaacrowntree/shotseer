// Stream G2: drag photos and clips out of Shotseer to Finder, File Explorer, the desktop or another
// app. The page's own drag is cancelled and a native one starts instead (app/src/share.rs `drag_out`,
// the `drag` crate): the shots' files as they are (RAW + JPEG twin, the XMP sidecar that carries
// the edit, a clip's camera XML), or with Alt/⌥ held the pictures as they look (rendered like Copy
// picture; clips stay files). A tile in the selection drags the whole selection.
import { commands } from "./bindings";
import { grid } from "./selection.svelte";
import { say } from "./messages.svelte";
import type { Shot } from "./types";

/** `dragstart` on a photo or clip: drag `s` (or the selection it's part of) out of the window. */
export function dragOut(e: DragEvent, s: Shot, list?: Shot[]) {
  e.preventDefault();
  const sel = list ?? grid.sel?.targets() ?? [];
  const shots = sel.length > 1 && sel.some((x) => x.thumb === s.thumb) ? sel : [s];
  commands.dragOut(shots.map((x) => x.thumb), e.altKey ? "Edited" : "Originals").catch((err) => say.fail("drag them out", err));
}
