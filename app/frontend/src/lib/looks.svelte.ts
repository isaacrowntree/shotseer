// Looks for a selection (stream UICLUB, ADR 0028): "Apply a look…" from the grid's menu, the day's
// toolbar or Ctrl/⌘+Shift+Y opens the Looks sheet on the chosen photos; the look is applied in the
// background, one photo at a time (`looks_apply`), as one undo step for them all. Photos whose check
// isn't ok (a face may be missed, the lift misses part of someone) are kept here with the reason,
// so the sheet can list them and open each one.
import { commands, events, type LookResult_Serialize as LookResult } from "./bindings";
import { say } from "./messages.svelte";
import { undo } from "./undo";
import { announce } from "./announce";
import { plural } from "./format";
import type { Edit, Shot } from "./types";

type Job = {
  look: string;
  total: number;
  done: number;
  current: string | null;
  results: LookResult[];
  finished: boolean;
  cancelled: boolean;
};

class Looks {
  /** The sheet is open on these photos (the chooser, then the run). */
  open = $state<{ shots: Shot[] } | null>(null);
  /** The run going (or the last one, until a new one starts). */
  job = $state<Job | null>(null);
  /** The photos the last run was on, by path (to open the ones that need a look). */
  shots = new Map<string, Shot>();
  /** The look chosen last (the sheet's default). */
  last = $state("club");
  private listening = false;

  /** The results whose check needs a look, or that failed. */
  flagged(): LookResult[] {
    return (this.job?.results ?? []).filter((r) => !r.ok || r.why);
  }

  show(shots: Shot[]) {
    const photos = shots.filter((s) => s.kind !== "video");
    if (!photos.length) { say.note("Select photos to apply a look to (clips can't take one)."); return false; }
    this.open = { shots: photos };
  }

  async start(shots: Shot[], look: string, name: string, amount: number) {
    this.listen();
    this.last = look;
    this.shots = new Map(shots.map((s) => [s.view, s]));
    this.job = { look: name, total: shots.length, done: 0, current: null, results: [], finished: false, cancelled: false };
    try { await commands.looksApply(shots.map((s) => s.view), look, amount); }
    catch (e) { this.job = null; say.fail(`apply ${name}`, e); }
  }

  cancel() { commands.looksCancel().catch(() => {}); }

  private listen() {
    if (this.listening) return;
    this.listening = true;
    events.looksProgress.listen(({ payload: p }) => {
      const j = this.job;
      if (!j) return;
      j.done = p.done; j.current = p.current;
      if (p.result) {
        j.results.push(p.result);
        const s = this.shots.get(p.result.file);
        if (s && p.result.ok) s.edited = true;
      }
      if (p.finished) { j.finished = true; j.cancelled = p.cancelled; this.finished(j); }
    });
  }

  private finished(j: Job) {
    const ok = j.results.filter((r) => r.ok && r.before && r.after);
    const flagged = this.flagged().length;
    if (ok.length) {
      const put = (which: "before" | "after") => () => commands.saveEdits(ok.map((r) => [r.file, r[which] as Edit] as [string, Edit]));
      undo.push(`${j.look} on ${plural(ok.length, "photo")}`, put("before"), put("after"));
    }
    const words = `${j.look}${j.cancelled ? " stopped" : ""}: ${plural(ok.length, "photo")} done${flagged ? `, ${flagged} need${flagged === 1 ? "s" : ""} a look` : ""}`;
    announce(words);
    if (!this.open) {
      if (flagged) say.offer(words, "Show them", () => { this.open = { shots: [...this.shots.values()] }; });
      else say.note(words);
    }
  }
}

export const looks = new Looks();
