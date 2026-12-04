// Lights (Lightroom's L), on the stage: the loupe and Compare/Survey. On → dimmed (the panels step back until
// you point at them) → off (only the photos) → on. The whole window follows through <html data-lights> (the
// sidebar and title bar too, App.svelte); each view dims its own chrome by its `level`.

import { announce } from "./announce";

const SAID = ["Lights on", "Lights dimmed: the panels step back until you point at them", "Lights off: only the photos"];

export class Lights {
  level = $state<0 | 1 | 2>(0);
  /** Call once in a component's setup: the window follows `level`, and is lit again when the view goes. */
  constructor() {
    $effect(() => {
      const root = document.documentElement;
      if (this.level) root.dataset.lights = this.level === 1 ? "dim" : "off";
      else delete root.dataset.lights;
      return () => { delete root.dataset.lights; };
    });
  }
  cycle() {
    this.level = ((this.level + 1) % 3) as 0 | 1 | 2;
    announce(SAID[this.level]);
  }
  /** "on" | "dim" | "off", for a data attribute or a class. */
  get name() { return (["on", "dim", "off"] as const)[this.level]; }
}
