// Stream G: right-click menus (Control-click on the Mac, M31). One menu at a time, drawn by
// components/ContextMenu.svelte; `shotMenu` is the menu every photo tile shares (J4-07, J4-14,
// J10 entry points), acting on the selection when the tile is part of it.
import { app } from "./state.svelte";
import { grid } from "./selection.svelte";
import { marks } from "./marks.svelte";
import { looks } from "./looks.svelte"; // stream UICLUB
import { commands } from "./bindings";
import { say } from "./messages.svelte"; // ADR 0030
import { kbd, os, plural } from "./format";
import { trashRejects } from "./rejects.svelte"; // rejects to the Trash from anywhere
import { framesOf, isMerged, kindName, openCompare } from "./stacks";
import type { Installed, Shot } from "./types";

export type MenuItem = { label: string; keys?: string; run: () => void; disabled?: boolean; id?: string } | "sep";

export const menu = $state<{ x: number; y: number; items: MenuItem[] } | { x: 0; y: 0; items: [] }>({ x: 0, y: 0, items: [] });

export function openMenu(e: MouseEvent, items: MenuItem[]) {
  e.preventDefault();
  e.stopPropagation();
  menu.x = e.clientX;
  menu.y = e.clientY;
  menu.items = items;
}
export function closeMenu() { menu.items = []; }

/** "Show in Finder" on the Mac, "Show in File Explorer" on Windows, "Show in folder" on Linux (M11). */
export const revealLabel = os.reveal;

/** Copy the photo as it looks with its edit (Ctrl/⌘+C): a picture other apps paste. The PNG is
 *  promised to the clipboard at once, so the key press still counts as the user's gesture. */
export async function copyImage(s: Shot) {
  if (s.kind === "video") { say.note("Clips can't be copied as a picture: Copy path instead."); return; }
  let size = "";
  const png = (async () => {
    const r = await commands.copyImage(s.view);
    size = `${r.width} × ${r.height}`;
    const bytes = Uint8Array.from(atob(r.url.slice(r.url.indexOf(",") + 1)), (c) => c.charCodeAt(0));
    const bmp = await createImageBitmap(new Blob([bytes], { type: "image/jpeg" }));
    const c = new OffscreenCanvas(bmp.width, bmp.height);
    c.getContext("2d")!.drawImage(bmp, 0, 0);
    return await c.convertToBlob({ type: "image/png" });
  })();
  try {
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
    say.note(`Copied ${s.name} (${size}) as a picture`);
  } catch (e) {
    say.fail("copy the picture", e);
  }
}

export async function copyPaths(list: Shot[]) {
  const text = list.map((s) => s.thumb).join("\n");
  try {
    await navigator.clipboard.writeText(text);
    say.note(list.length === 1 ? `Copied the path of ${list[0].name}` : `Copied ${list.length} paths`);
  } catch (e) { say.fail("copy the paths", e); }
}

export async function share(list: Shot[]) {
  const files = list.filter((s) => s.kind !== "video").map((s) => s.view);
  if (!files.length) return;
  try { await commands.shareFiles(files); } catch (e) { say.fail("share the photos", e); }
}

/** Lightroom Classic and LightCraft, when installed (ADR 0019): asked once, for "Open in …". */
let editors: Installed[] = [];
commands.installedEditors().then((e) => { editors = e; }).catch(() => {});

/** "Open in Lightroom Classic / LightCraft" for the photos (their RAWs, which carry the sidecars). */
function openIn(photos: Shot[], n: string): MenuItem[] {
  return editors.map((e) => ({
    id: `open-in-${e.editor}`, label: `Open in ${e.name}${n}`, disabled: !photos.length,
    run: () => commands.openInEditor(e.editor, photos.map((x) => x.thumb)).catch((err) => say.fail(`open the photos in ${e.name}`, err)),
  }));
}

/** What the photo menus offer. `leave` runs first for the items that go somewhere else (the loupe
 *  closes itself), `exportThis` replaces the plain Export (the loupe saves its edit first). */
type MenuOpts = {
  inDay?: boolean; leave?: () => void; exportThis?: () => void;
  /** The loupe and Edit: "Reset edit" for the photo shown (off when it has no edit). */
  resetEdit?: { run: () => void; disabled: boolean };
};

function photoItems(s: Shot, list: Shot[], opts: MenuOpts): MenuItem[] {
  const sel = grid.sel?.targets() ?? [];
  const many = sel.length > 1 && sel.some((x) => x.thumb === s.thumb) ? sel : [s];
  const photos = many.filter((x) => x.kind !== "video");
  const n = many.length > 1 ? ` (${many.length})` : "";
  const leave = opts.leave ?? (() => {});
  return [
    ...(opts.inDay ? [] : [{ id: "show-day", label: "Show in its day", run: () => { leave(); app.showDayOf(s); } }]),
    // A merged set (HDR, NR): the frames it was merged from, side by side in Compare.
    ...(isMerged(s) ? [{ id: "set-frames", label: `Show the ${s.stack?.size ?? ""} frames of this ${kindName(s)} set`.replace("  ", " "), run: () => { const f = framesOf(s, list); if (f.length > 1) { leave(); openCompare(f, s); } else say.note("The set's frames aren't in this view: open its day."); } }] : []),
    { id: "similar", label: "Find similar photos", run: () => { leave(); app.findSimilar(s); }, disabled: s.kind === "video" },
    { id: "keywords", label: `Keywords${n}…`, keys: kbd("keywords"), disabled: !photos.length, run: () => { app.keywordsFor = photos; } },
    { id: "apply-look", label: `Apply a look${n}…`, keys: kbd("apply-look"), disabled: !photos.length, run: () => { looks.show(photos); } },
    ...(opts.resetEdit ? [{ id: "reset-edit", label: "Reset edit", keys: kbd("reset"), disabled: opts.resetEdit.disabled, run: opts.resetEdit.run }] : []),
    "sep",
    { id: "copy-image", label: "Copy picture", keys: kbd("copy-image"), run: () => copyImage(s), disabled: s.kind === "video" },
    { id: "copy-path", label: many.length > 1 ? `Copy paths${n}` : "Copy path", run: () => copyPaths(many) },
    ...(os.share ? [{ id: "share", label: `Share${n}…`, run: () => share(many), disabled: !photos.length }] : []),
    {
      id: "export", label: `Export${n}…`, keys: kbd("export"), disabled: !photos.length,
      run: () => {
        if (opts.exportThis) { opts.exportThis(); return; }
        app.exportOpen = {
          title: many.length > 1 ? `${many.length} photos` : s.name, current: many.length > 1 ? [] : [s.view],
          picks: list.filter((x) => x.kind !== "video" && marks.of(x).flag === "pick").map((x) => x.view),
          selected: many.length > 1 ? photos.map((x) => x.view) : [], event: "",
        };
      },
    },
    "sep",
    ...openIn(photos, n),
    { id: "reveal", label: revealLabel, keys: kbd("reveal"), run: () => commands.reveal(s.thumb).catch((err) => say.fail("show the file", err)) },
    // Rejects to the Trash (J9-05): the selection's rejects, with a confirm and Put back; never a key (D4).
    ...(many.some((x) => marks.of(x).flag === "reject") ? ["sep" as const, {
      id: "trash-rejects", label: `Move ${plural(many.filter((x) => marks.of(x).flag === "reject").length, "reject")} to ${os.trash}…`,
      run: () => { leave(); void trashRejects({ shots: many.filter((x) => marks.of(x).flag === "reject"), where: many.length > 1 ? "the selection" : s.name }); },
    }] : []),
  ];
}

/** The menu of a photo tile, on `list` (the grid's shots, for the loupe). */
export function shotMenu(e: MouseEvent, s: Shot, list: Shot[], opts: { inDay?: boolean } = {}) {
  const items: MenuItem[] = [
    { id: "open", label: "Open", run: () => { const i = list.findIndex((x) => x.thumb === s.thumb); if (i >= 0) app.viewer = { list, index: i }; } },
    ...photoItems(s, list, opts),
  ];
  openMenu(e, items);
}

/** Safelight: the loupe's photo menu (right-click on the picture): Find similar, its day and the
 *  file's folder live here and in the loupe's More menu, not in its footer. */
export function loupeMenu(e: MouseEvent, s: Shot, list: Shot[], opts: MenuOpts) {
  openMenu(e, photoItems(s, list, opts));
}
