// Stacks in the UI (ADR 0019, stream E): bursts and brackets (grouped by Rust from shot times, so the
// grid never regroups when the analysis replies, J3-01), your own stacks and a tool's outputs with their
// original. Every view uses these helpers: the day grid, the loupe's filmstrip and Compare/Survey.
import { app } from "./state.svelte";
import { say } from "./messages.svelte";
import { marks } from "./marks.svelte";
import { plural } from "./format";
import type { Cull, Shot } from "./types";

export const stackId = (s: Shot) => (s.stack && s.stack.size > 1 ? s.stack.id : null);

/** A set the camera shot to be merged (an HDR or NR set, `rawdev::merge`): one photo, never opened
 *  into its frames; its top frame stands for it and carries its edit. */
export const isMerged = (s: Shot) => s.stack?.kind === "hdr" || s.stack?.kind === "nr";

/** The frames of the merged sets in the day on screen (DayView keeps it), for "Show the frames":
 *  the loupe's list holds only each set's top. */
export const setFrames = new Map<string, Shot[]>();

/** A merged set's frames: from the day on screen, else from `list`. */
export const framesOf = (s: Shot, list: Shot[]): Shot[] => {
  const id = stackId(s);
  if (!id) return [];
  const known = setFrames.get(id);
  return known && known.length > 1 ? known : list.filter((x) => stackId(x) === id);
};

/** The frames of each stack in `shots`, in the order shown. */
export function membersOf(shots: Shot[]): Map<string, Shot[]> {
  const m = new Map<string, Shot[]>();
  for (const s of shots) {
    const id = stackId(s);
    if (!id) continue;
    if (!m.has(id)) m.set(id, []);
    m.get(id)!.push(s);
  }
  return m;
}

/** "Burst", "Bracket", "Stack", "Edits" for a stack's kind. */
export function kindName(s: Shot): string {
  switch (s.stack?.kind) {
    case "bracket": return "Bracket";
    case "hdr": return "HDR";
    case "nr": return "NR";
    case "manual": return "Stack";
    case "tool": return "Edits";
    default: return "Burst";
  }
}

/** "×5 · 1 pick · 3 rejects" (J3-02): what a collapsed stack holds, from your marks. */
export function summary(members: Shot[]): string {
  let picks = 0, rejects = 0;
  for (const s of members) {
    const f = marks.of(s).flag;
    if (f === "pick") picks++;
    else if (f === "reject") rejects++;
  }
  const parts = [`×${members.length}`];
  if (picks) parts.push(plural(picks, "pick"));
  if (rejects) parts.push(plural(rejects, "reject"));
  if (picks + rejects === members.length) parts.push("all reviewed");
  return parts.join(" · ");
}

/**
 * The frame that stands for a collapsed stack (J3-02): your pick in it, else the frame chosen when the
 * stack was first shown (the analysis' best if it was known then, else the stack's top), kept for the
 * session so the tile never switches under you.
 */
export class Representatives {
  private chosen = new Map<string, string>();
  of(id: string, members: Shot[], cull: Record<string, Cull>): Shot {
    const pick = members.find((s) => marks.of(s).flag === "pick");
    if (pick) return pick;
    const k = this.chosen.get(id);
    const kept = k ? members.find((s) => s.thumb === k) : undefined;
    if (kept) return kept;
    // Your stack shows the top you chose; a tool's stack its original; a burst the analysis' best if known.
    // A merged set: always its top (the frame its edit is kept on).
    if (members[0] && isMerged(members[0])) return members.find((s) => s.stack?.top) ?? members[0];
    const ranked = members[0]?.stack?.kind === "burst";
    const best = ranked ? members.find((s) => cull[s.id]?.best && cull[s.id]?.suggested) ?? members.find((s) => cull[s.id]?.best) : undefined;
    const r = best ?? members.find((s) => s.stack?.top) ?? members[0];
    this.chosen.set(id, r.thumb);
    return r;
  }
}

/** Open Compare (or Survey) on `list` with `around` as the Candidate and the suggested best as the Select. */
export function openCompare(list: Shot[], around: Shot | null, survey = false): boolean {
  if (list.length < 2) {
    say.note("Compare needs two photos or more: select them, or a stack.");
    return false;
  }
  const best = list.findIndex((s) => app.dayCull[s.id]?.best && app.dayCull[s.id]?.suggested);
  const pick = list.findIndex((s) => marks.of(s).flag === "pick");
  const select = pick >= 0 ? pick : best >= 0 ? best : 0;
  let candidate = around ? list.findIndex((s) => s.thumb === around.thumb) : -1;
  if (candidate < 0 || candidate === select) candidate = select === 0 ? 1 : 0;
  app.compare = { list, select, candidate, survey, dropped: [] };
  return true;
}

/** What Compare/Survey covers from a shot: the selection when it holds several, else the shot's stack. */
export function compareSet(shot: Shot | null, selected: Shot[], all: Shot[]): Shot[] {
  if (selected.length > 1) return selected;
  const id = shot && stackId(shot);
  return id ? all.filter((s) => stackId(s) === id) : [];
}

/** Every visible reason for a verdict (J3-07, E-A4), worst first. */
export function verdictChips(c: Cull | null | undefined): { text: string; why: string; bad: boolean }[] {
  if (!c) return [];
  const out: { text: string; why: string; bad: boolean }[] = [];
  const why = (k: RegExp) => c.reasons.find((r) => k.test(r)) ?? "";
  if (c.misfire) out.push({ text: "Misfire", why: why(/black|blown|detail/), bad: true });
  if (c.blurry) out.push({ text: "Soft", why: why(/^soft/), bad: true });
  if (c.eyes_closed) out.push({ text: "Eyes closed", why: why(/eyes closed/), bad: true });
  if (c.soft_face) {
    // stream E2: the eyes soft on a sharp head ("focus on the ear, not the eye") has its own chip.
    const eyes = why(/not the eye/);
    out.push(eyes ? { text: "Focus missed the eyes", why: eyes, bad: true } : { text: "Focus missed the face", why: why(/focus missed/), bad: true });
  }
  if (c.suggested) out.push({ text: "Suggested", why: why(/best of|sharp|best \d+/) || "a strong frame", bad: false });
  if (c.close_call) out.push({ text: "Close call", why: why(/close call/), bad: false });
  return out;
}
