// Size changes, answered once per frame (Safelight): a ResizeObserver whose callback changes layout in
// the same turn (folding the loupe's buttons, moving a pinned card, reserving the tether bar's room) makes
// WebKit report "ResizeObserver loop completed with undelivered notifications". Every observer in the app
// goes through here: the work runs on the next animation frame, at most once per frame.

/** Call `fn` after any of `els` changes size (and once now). Returns the stop function. */
export function onResize(els: (Element | null | undefined)[], fn: () => void): () => void {
  let frame = 0;
  const run = () => {
    if (frame) return;
    frame = requestAnimationFrame(() => { frame = 0; fn(); });
  };
  const ro = new ResizeObserver(run);
  for (const el of els) if (el) ro.observe(el);
  run();
  return () => { ro.disconnect(); cancelAnimationFrame(frame); };
}
