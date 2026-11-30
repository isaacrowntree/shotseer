// Stream G: right-click menus (Control-click on the Mac, M31). One menu at a time, drawn by
// components/ContextMenu.svelte; `shotMenu` is the menu every photo tile shares (J4-07, J4-14,
// J10 entry points), acting on the selection when the tile is part of it.
import { app } from "./state.svelte";
import { grid } from "./selection.svelte";
import { marks } from "./marks.svelte";
import { looks } from "./looks.svelte"; // stream UICLUB
import { commands } from "./bindings";
import { kbd, platform } from "./format";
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
export const revealLabel = platform === "mac" ? "Show in Finder" : platform === "windows" ? "Show in File Explorer" : "Show in folder";

/** Copy the photo as it looks with its edit (Ctrl/⌘+C): a picture other apps paste. The PNG is
 *  promised to the clipboard at once, so the key press still counts as the user's gesture. */
export async function copyImage(s: Shot) {
  if (s.kind === "video") { app.showToast("Clips can't be copied as a picture: Copy path instead."); return; }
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
    app.showToast(`Copied ${s.name} (${size}) as a picture`);
  } catch (e) {
    app.showToast(`Couldn't copy the picture: ${String(e).replace(/^Error: /, "")}`, true);
  }
}

export async function copyPaths(list: Shot[]) {
  const text = list.map((s) => s.thumb).join("\n");
  try {
    await navigator.clipboard.writeText(text);
    app.showToast(list.length === 1 ? `Copied the path of ${list[0].name}` : `Copied ${list.length} paths`);
  } catch (e) { app.showToast(String(e), true); }
}

export async function share(list: Shot[]) {
  const files = list.filter((s) => s.kind !== "video").map((s) => s.view);
  if (!files.length) return;
  try { await commands.shareFiles(files); } catch (e) { app.showToast(String(e), true); }
}

/** Lightroom Classic and LightCraft, when installed (ADR 0019): asked once, for "Open in …". */
let editors: Installed[] = [];
commands.installedEditors().then((e) => { editors = e; }).catch(() => {});

/** "Open in Lightroom Classic / LightCraft" for the photos (their RAWs, which carry the sidecars). */
function openIn(photos: Shot[], n: string): MenuItem[] {
  return editors.map((e) => ({
    id: `open-in-${e.editor}`, label: `Open in ${e.name}${n}`, disabled: !photos.length,
    run: () => commands.openInEditor(e.editor, photos.map((x) => x.thumb)).catch((err) => app.showToast(`Couldn't open in ${e.name}: ${err}`, true)),
  }));
}

/** The menu of a photo tile, on `list` (the grid's shots, for the loupe). */
export function shotMenu(e: MouseEvent, s: Shot, list: Shot[], opts: { inDay?: boolean } = {}) {
  const sel = grid.sel?.targets() ?? [];
  const many = sel.length > 1 && sel.some((x) => x.thumb === s.thumb) ? sel : [s];
  const photos = many.filter((x) => x.kind !== "video");
  const n = many.length > 1 ? ` (${many.length})` : "";
  const items: MenuItem[] = [
    { id: "open", label: "Open", run: () => { const i = list.findIndex((x) => x.thumb === s.thumb); if (i >= 0) app.viewer = { list, index: i }; } },
    ...(opts.inDay ? [] : [{ id: "show-day", label: "Show in its day", run: () => app.showDayOf(s) }]),
    { id: "similar", label: "Find similar photos", run: () => app.findSimilar(s), disabled: s.kind === "video" },
    { id: "keywords", label: `Keywords${n}…`, keys: kbd("keywords"), disabled: !photos.length, run: () => { app.keywordsFor = photos; } },
    { id: "apply-look", label: `Apply a look${n}…`, keys: kbd("apply-look"), disabled: !photos.length, run: () => { looks.show(photos); } },
    "sep",
    { id: "copy-image", label: "Copy picture", keys: kbd("copy-image"), run: () => copyImage(s), disabled: s.kind === "video" },
    { id: "copy-path", label: many.length > 1 ? `Copy paths${n}` : "Copy path", run: () => copyPaths(many) },
    ...(platform === "mac" || platform === "windows" ? [{ id: "share", label: `Share${n}…`, run: () => share(many), disabled: !photos.length }] : []),
    {
      id: "export", label: `Export${n}…`, keys: kbd("export"), disabled: !photos.length,
      run: () => {
        app.exportOpen = {
          title: many.length > 1 ? `${many.length} photos` : s.name, current: many.length > 1 ? [] : [s.view],
          picks: list.filter((x) => x.kind !== "video" && marks.of(x).flag === "pick").map((x) => x.view),
          selected: many.length > 1 ? photos.map((x) => x.view) : [], event: "",
        };
      },
    },
    "sep",
    ...openIn(photos, n),
    { id: "reveal", label: revealLabel, keys: kbd("reveal"), run: () => commands.reveal(s.thumb).catch((err) => app.showToast(String(err), true)) },
  ];
  openMenu(e, items);
}
