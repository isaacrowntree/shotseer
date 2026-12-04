// Stream DESKUI: whether phones can reach this library now, and from where (the phone library, ADR
// 0025): the badge in the window's chrome (ReachBadge.svelte) and its popover. The state is what the
// app reports (`mobile_reach`, the `phone-reach` event: serving, the tunnel's connections), never the
// switch alone; app/src/mobile.rs `reach_of` is the one rule, shared with the tray.
import { commands, events } from "./bindings";
import type { PhoneReach } from "./bindings";
import { announce } from "./announce";
import { problemText } from "./messages.svelte";

/** What the badge says for each state ("Online" is the one that matters: reachable from anywhere). */
export const BADGE: Record<PhoneReach["state"], { text: string; long: string }> = {
  off: { text: "", long: "Phone library off" },
  starting: { text: "Starting…", long: "Phone library starting" },
  lan: { text: "This network", long: "Phone library on this network only" },
  online: { text: "Online", long: "Phone library online: reachable from anywhere through Cloudflare" },
  problem: { text: "Phone: problem", long: "Phone library has a problem" },
};

export const MODE: Record<PhoneReach["reach"], string> = {
  auto: "Automatic: anywhere, this network as a fallback",
  tunnel: "Anywhere (Cloudflare Tunnel)",
  lan: "On this network only",
};

class Reach {
  now = $state<PhoneReach | null>(null);
  /** The badge's popover is open. */
  open = $state(false);
  busy = $state(false);
  private started = false;

  /** Ask once and follow the app's reports from then on. */
  start() {
    if (this.started) return;
    this.started = true;
    commands.mobileReach().then((r) => { if (!this.now) this.now = r; }).catch(() => {});
    events.phoneReach.listen(({ payload }) => {
      const was = this.now?.state;
      this.now = payload;
      if (was && was !== payload.state && payload.state !== "starting") announce(BADGE[payload.state].long);
    });
  }

  async refresh() {
    try { this.now = await commands.mobileReach(); } catch { /* the event keeps it current */ }
  }

  /** The big switch: off stops serving at once, the tunnel too; paired phones stay paired. */
  async set(on: boolean): Promise<string | null> {
    this.busy = true;
    try {
      await commands.mobileSetOn(on);
      await this.refresh();
      return null;
    } catch (e) {
      return problemText(e, on ? "turn the phone library on" : "turn the phone library off");
    } finally {
      this.busy = false;
    }
  }
}

export const reach = new Reach();
