// "Move Rejects to Trash" from anywhere (J9-05, ui-decisions D4): a day, a month, a year, the whole
// library, search results, a collection, the selection. Always a button or menu item with a confirm,
// never a key; the OS Trash / Recycle Bin with Put back. The flags are read again by the library
// (`trash::rejects_of`), so a shot goes only when its flag there is Reject, whatever the view shows.
import { app } from "./state.svelte";
import { say } from "./messages.svelte";
import { commands } from "./bindings";
import { marks } from "./marks.svelte";
import { fmtBytes, fmtN, os, plural } from "./format";
import type { Shot } from "./types";

/** What a view offers: its day folders and/or its shots, and words for where they are. */
export type Scope = { days?: string[]; shots?: Shot[]; where: string };

const pathOf = (s: Shot) => s.files[0]?.path ?? s.thumb;

/** The rejects among shots on screen, by your marks now (for a button's count). */
export const rejectsAmong = (shots: Shot[]) => shots.filter((s) => marks.of(s).flag === "reject");

/** The scope of the view on screen, for File › Move Rejects to Trash…; set by each view while shown. */
let current: (() => Scope | null) | null = null;
export function offerRejects(scope: () => Scope | null) {
  current = scope;
  return () => { if (current === scope) current = null; };
}

/** File › Move Rejects to Trash…: the view on screen, or says where it works. */
export function trashRejectsHere() {
  const s = current?.();
  if (!s) { say.note("Open a day, a month, the library, a search or a collection to move its rejects to the " + os.trash + "."); return; }
  void trashRejects(s);
}

/** Ask, then move the scope's rejects (each shot whole: RAW, JPEG, sidecar) to the Trash. */
export async function trashRejects(scope: Scope) {
  const days = scope.days ?? [];
  const shots = (scope.shots ?? []).map(pathOf);
  try {
    const [n, files, bytes] = await commands.rejectsToTrashPreview(days, shots);
    if (!n) { say.note(`No rejects ${scope.where}.`); return; }
    app.confirm = {
      title: `Move ${plural(n, "reject")} to the ${os.trash}?`,
      body: `${fmtN(files)} files (${fmtBytes(bytes)}): each shot's RAW, JPEG and sidecar. Nothing is deleted for good: Put back (here, or in the ${os.trash}) brings them back with their flags and edits. If Lightroom has them, it will show them as missing.`,
      items: [{ k: "From", v: [scope.where] }],
      go: `Move to ${os.trash}`,
      onGo: async () => {
        try {
          const r = await commands.rejectsToTrash(days, shots);
          await refresh();
          const logs = r.logs;
          const putBack = async () => {
            try {
              let back = 0;
              const errs: [string, string][] = [];
              for (const log of logs) { const [b, e] = await commands.putBack(log); back += b; errs.push(...e); }
              await refresh();
              if (errs.length) say.problem(`Put back ${fmtN(back)} files; ${errs.length} couldn't be: ${errs[0][1]}`);
              else say.note(`Put back ${fmtN(back)} files.`);
            } catch (e) { say.fail("put the files back", e); }
          };
          const action = logs.length ? { label: "Put back", run: putBack } : undefined;
          if (r.errors.length) say.problem(`Moved ${fmtN(r.files)} files; ${r.errors.length} stayed: ${r.errors[0][1]}`, action);
          else if (action) say.offer(`Moved ${plural(r.shots, "reject")} (${fmtBytes(r.bytes)}) to the ${os.trash}.`, action.label, action.run);
          else say.note(`Moved ${plural(r.shots, "reject")} (${fmtBytes(r.bytes)}) to the ${os.trash}.`);
        } catch (e) { say.fail(`move the rejects to the ${os.trash}`, e); }
      },
    };
  } catch (e) { say.fail(`move the rejects to the ${os.trash}`, e); }
}

/** Every view shows what's left: days reload, the library's counts too, open searches re-run. */
async function refresh() {
  app.dayCache.clear();
  app.dayReload++;
  app.rejectsMoved++;
  await app.refreshLibraries();
}
