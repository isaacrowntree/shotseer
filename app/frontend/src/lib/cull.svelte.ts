// Culling helpers shared by the grid, the loupe and Compare (stream E, E2): the visible auto-advance
// toggle (J3-10), "Show latest" while tethering, the loupe filmstrip's window (long days don't render
// every thumbnail), drag-to-pan for zoomed pictures (J3-13) and keeping the zoomed point when stepping
// through a burst.
import { store } from "./format";
export { FILM_HALF, filmWindow } from "./filmstrip";

class CullPrefs {
  /** J3-10: after P, X, U, a star or a label, on to the next photo (Caps Lock does the same while on). */
  autoAdvance = $state<boolean>(store.get("autoAdvance", false));
  /** While tethering, the loupe follows each new frame from the camera. */
  showLatest = $state<boolean>(store.get("showLatest", false));
  toggleAdvance() { this.autoAdvance = !this.autoAdvance; store.set("autoAdvance", this.autoAdvance); }
  toggleLatest() { this.showLatest = !this.showLatest; store.set("showLatest", this.showLatest); }
}

export const cull = new CullPrefs();

/** Where a zoomed view is looking: its scroll centre as fractions of what it scrolls. */
export function viewFractions(el: HTMLElement): [number, number] {
  const fx = el.scrollWidth > 0 ? (el.scrollLeft + el.clientWidth / 2) / el.scrollWidth : 0.5;
  const fy = el.scrollHeight > 0 ? (el.scrollTop + el.clientHeight / 2) / el.scrollHeight : 0.5;
  return [fx, fy];
}

/** Look at the same fractions again (after the picture under it changed). */
export function lookAt(el: HTMLElement, [fx, fy]: [number, number]) {
  el.scrollLeft = fx * el.scrollWidth - el.clientWidth / 2;
  el.scrollTop = fy * el.scrollHeight - el.clientHeight / 2;
}

/**
 * Drag to pan a scrolled (zoomed) element, as in Lightroom: press and move scrolls it; a press that
 * didn't move stays a click (so click still zooms in and out); a click that ends a drag is swallowed.
 * `active()` says whether the element is zoomed now.
 */
export function pannable(node: HTMLElement, active: () => boolean) {
  let start: { x: number; y: number; left: number; top: number; id: number } | null = null;
  let moved = false;
  const down = (e: PointerEvent) => {
    if (e.button !== 0 || !active()) return;
    start = { x: e.clientX, y: e.clientY, left: node.scrollLeft, top: node.scrollTop, id: e.pointerId };
    moved = false;
  };
  const move = (e: PointerEvent) => {
    if (!start || e.pointerId !== start.id) return;
    const dx = e.clientX - start.x, dy = e.clientY - start.y;
    if (!moved && Math.hypot(dx, dy) < 4) return;
    if (!moved) { moved = true; node.classList.add("panning"); try { node.setPointerCapture(e.pointerId); } catch { /* gone */ } }
    node.scrollLeft = start.left - dx;
    node.scrollTop = start.top - dy;
    e.preventDefault();
  };
  const up = () => {
    if (!start) return;
    start = null;
    node.classList.remove("panning");
    // The click that follows a drag isn't a zoom.
    if (moved) setTimeout(() => (moved = false), 0);
  };
  const click = (e: MouseEvent) => { if (moved) { e.stopPropagation(); e.preventDefault(); moved = false; } };
  const drag = (e: DragEvent) => { if (active()) e.preventDefault(); };
  node.addEventListener("pointerdown", down);
  node.addEventListener("pointermove", move);
  node.addEventListener("pointerup", up);
  node.addEventListener("pointercancel", up);
  node.addEventListener("click", click, true);
  node.addEventListener("dragstart", drag);
  return {
    destroy() {
      node.removeEventListener("pointerdown", down);
      node.removeEventListener("pointermove", move);
      node.removeEventListener("pointerup", up);
      node.removeEventListener("pointercancel", up);
      node.removeEventListener("click", click, true);
      node.removeEventListener("dragstart", drag);
    },
  };
}
