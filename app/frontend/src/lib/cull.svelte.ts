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
  // Pointer events, so a mouse and a pen pan alike (touch scrolls the zoomed element natively): the
  // primary pointer, captured from the press, while its main button is down.
  let start: { x: number; y: number; left: number; top: number; id: number } | null = null;
  let moved = false;
  /** A pan really moved: the next click is the drag's own release (cleared there, or on the next press). */
  let dragged = false;
  const down = (e: PointerEvent) => {
    dragged = false; // a click the webview never sent can't eat a later real one
    press(e);
  };
  /** The main button went down: a pointerdown, or (Pointer Events' chorded press: another button is
   *  already down, so the browser sends a pointermove with `button` 0) a move. WebKitGTK can report the
   *  secondary button as still held after a context menu (stream E2's UI test saw buttons 2, then 3). */
  const press = (e: PointerEvent) => {
    if (e.button !== 0 || !e.isPrimary || e.pointerType === "touch" || !active()) return;
    start = { x: e.clientX, y: e.clientY, left: node.scrollLeft, top: node.scrollTop, id: e.pointerId };
    moved = false;
    // The pointer is captured only once the press moves (below): captured from the press, the release
    // and so the click land on this node, never on the picture, and a click there (zoom back out) was lost.
    // No text selection or native image drag (it would take the pointer away).
    e.preventDefault();
  };
  const move = (e: PointerEvent) => {
    if (!start && e.button === 0 && e.buttons & 1) { dragged = false; press(e); return; }
    if (!start || !e.isPrimary) return;
    if (!(e.buttons & 1)) { end(); return; }
    const dx = e.clientX - start.x, dy = e.clientY - start.y;
    if (!moved && Math.hypot(dx, dy) < 4) return;
    if (!moved) {
      moved = true; node.classList.add("panning");
      try { node.setPointerCapture(start.id); } catch { /* a synthetic or finished pointer */ }
    }
    node.scrollLeft = start.left - dx;
    node.scrollTop = start.top - dy;
    e.preventDefault();
  };
  const end = () => {
    if (!start) return;
    start = null;
    node.classList.remove("panning");
    if (moved) dragged = true;
    moved = false;
  };
  // The click that ends a drag isn't a zoom.
  const click = (e: MouseEvent) => { if (dragged) { e.stopPropagation(); e.preventDefault(); dragged = false; } };
  const drag = (e: DragEvent) => { if (active()) e.preventDefault(); };
  const on: [string, EventListener, boolean?][] = [
    ["pointerdown", down as EventListener], ["pointermove", move as EventListener], ["pointerup", end], ["pointercancel", end],
    ["click", click as EventListener, true], ["dragstart", drag as EventListener],
  ];
  for (const [k, f, cap] of on) node.addEventListener(k, f, cap);
  return { destroy() { end(); for (const [k, f, cap] of on) node.removeEventListener(k, f, cap); } };
}

/** A trackpad pinch on `node`, once per gesture: `dir` +1 spreading the fingers (zoom in), -1 pinching
 *  (zoom out), at the point between them. WebKit on macOS sends `gesture*` events with a scale; other
 *  engines (and WebKit for some trackpads) send `wheel` with `ctrlKey` set. The page itself never zooms. */
export function pinchable(node: HTMLElement, on: (dir: 1 | -1, x: number, y: number) => void) {
  let fired = false, acc = 0, idle: ReturnType<typeof setTimeout> | undefined;
  type Gesture = Event & { scale: number; clientX: number; clientY: number };
  const gstart = (e: Event) => { e.preventDefault(); fired = false; };
  const gchange = (e: Event) => {
    e.preventDefault();
    const g = e as Gesture;
    if (fired || Math.abs(g.scale - 1) < 0.12) return;
    fired = true;
    on(g.scale > 1 ? 1 : -1, g.clientX, g.clientY);
  };
  const gend = (e: Event) => { e.preventDefault(); fired = false; };
  const wheel = (e: WheelEvent) => {
    if (!e.ctrlKey) return; // a plain scroll pans the zoomed picture
    e.preventDefault();
    // One gesture is a run of wheel events; it ends when they stop.
    clearTimeout(idle);
    idle = setTimeout(() => { fired = false; acc = 0; }, 250);
    if (fired) return;
    acc += e.deltaY;
    if (Math.abs(acc) < 12) return;
    fired = true;
    on(acc < 0 ? 1 : -1, e.clientX, e.clientY);
  };
  const on_: [string, EventListener][] = [["gesturestart", gstart], ["gesturechange", gchange], ["gestureend", gend], ["wheel", wheel as EventListener]];
  for (const [k, f] of on_) node.addEventListener(k, f, { passive: false });
  return { destroy() { clearTimeout(idle); for (const [k, f] of on_) node.removeEventListener(k, f); } };
}

/** Pinch and two-finger scroll in Edit (cropping, spots), continuous: `zoom(factor, x, y)` about the point
 *  between the fingers, `pan(dx, dy)` for a plain scroll while zoomed. WebKit on macOS sends `gesture*`
 *  with a running scale; other engines send `wheel` with `ctrlKey` for a pinch. Only while `active()`;
 *  the page itself never zooms. */
export function editZoomable(node: HTMLElement, o: { active: () => boolean; zoom: (f: number, x: number, y: number) => void; pan: (dx: number, dy: number) => void }) {
  let opts = o, last = 1;
  type Gesture = Event & { scale: number; clientX: number; clientY: number };
  const gstart = (e: Event) => { if (!opts.active()) return; e.preventDefault(); last = 1; };
  const gchange = (e: Event) => {
    if (!opts.active()) return;
    e.preventDefault();
    const g = e as Gesture;
    if (g.scale > 0) { opts.zoom(g.scale / last, g.clientX, g.clientY); last = g.scale; }
  };
  const wheel = (e: WheelEvent) => {
    // A plain scroll something on top already used (the Spot tool sizes its spot) isn't a pan.
    if (!opts.active() || (!e.ctrlKey && e.defaultPrevented)) return;
    e.preventDefault();
    if (e.ctrlKey) opts.zoom(Math.exp(-e.deltaY * 0.01), e.clientX, e.clientY);
    else opts.pan(e.deltaX, e.deltaY);
  };
  const on: [string, EventListener][] = [["gesturestart", gstart], ["gesturechange", gchange], ["gestureend", gstart], ["wheel", wheel as EventListener]];
  for (const [k, f] of on) node.addEventListener(k, f, { passive: false });
  return { update(n: typeof o) { opts = n; }, destroy() { for (const [k, f] of on) node.removeEventListener(k, f); } };
}
