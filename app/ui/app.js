// Siftshot frontend: plain ES module, no build step.
window.__siftshotErrors = [];
addEventListener("error", (e) => window.__siftshotErrors.push(String(e.message)));
addEventListener("unhandledrejection", (e) => window.__siftshotErrors.push(String(e.reason)));
const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const listen = (ev, fn) => T.event.listen(ev, (e) => fn(e.payload));
const thumbUrl = (path, w = 480) => `${T.core.convertFileSrc(path, "thumb")}?w=${w}`;

// ---------- tiny helpers ----------
// replaceChildren() turns null into the text "null"; drop empty slots everywhere.
const _rc = Element.prototype.replaceChildren;
Element.prototype.replaceChildren = function (...kids) { return _rc.apply(this, kids.flat().filter((k) => k != null && k !== false && k !== "")); };
const $ = (s, el = document) => el.querySelector(s);
function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "html") el.innerHTML = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const k of kids.flat()) if (k != null && k !== false) el.append(k instanceof Node ? k : document.createTextNode(k));
  return el;
}
const fmtBytes = (b) => (b >= 1e12 ? `${(b / 1e12).toFixed(2)} TB` : b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`);
const fmtN = (n) => n.toLocaleString();
const plural = (n, word) => `${fmtN(n)} ${word}${n === 1 ? "" : "s"}`;
const clone = (o) => JSON.parse(JSON.stringify(o));
const store = {
  get(k, d) { try { const v = localStorage.getItem(k); return v == null ? d : JSON.parse(v); } catch { return d; } },
  set(k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch {} },
};
function imgLoaded(img) {
  img.addEventListener("load", () => img.classList.add("loaded"), { once: true });
  img.addEventListener("error", () => img.classList.add("loaded"), { once: true });
  return img;
}
/** "2026-11-08 Fiesta del Sol" → { date: "Sunday 8 November 2026", event: "Fiesta del Sol" } */
function dayName(folder, long = true) {
  const m = /^(\d{4}-\d{2}-\d{2})[ _-]*(.*)$/.exec(folder);
  if (!m) return { date: folder, event: "" };
  const d = new Date(m[1] + "T00:00:00");
  const date = d.toLocaleDateString(undefined, long ? { weekday: "long", day: "numeric", month: "long", year: "numeric" } : { weekday: "short", day: "numeric", month: "short" });
  return { date, event: m[2] };
}
function shortDate(iso) {
  const d = new Date(iso + "T00:00:00");
  return d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short", year: "numeric" });
}
const LAYOUTS = [
  ["{year}/{date}", "2026 / 2026-11-08"],
  ["{date}", "2026-11-08"],
  ["{year}/{month}/{date}", "2026 / 11 / 2026-11-08"],
  ["{year}/{month}", "2026 / 11"],
];

// ---------- state ----------
const S = {
  info: null,          // app_info
  settings: null,      // saved preset
  cards: [],
  view: { kind: "library", stream: "photos", day: null }, // or { kind: "import", root }
  imp: null,           // { card, work, preview, remember, filter, loading, progress, done }
  lib: { photos: [], videos: [] },
  viewer: null,        // { list, index }
  tile: store.get("tile", 168),
};

// ---------- boot ----------
async function boot() {
  document.documentElement.style.setProperty("--tile", `${S.tile}px`);
  S.info = await invoke("app_info");
  S.settings = S.info.settings;
  S.cards = S.info.cards;
  listen("cards", (cards) => { S.cards = cards; renderSidebar(); });
  listen("card-inserted", (card) => openImport(card));
  listen("import-progress", (p) => { if (S.imp) { S.imp.progress = p; renderInspectorFoot(); } });
  listen("import-done", onImportDone);
  $("#open-settings").addEventListener("click", () => openSettings(false));
  setupViewer();
  renderSidebar();
  if (S.cards.length) openImport(S.cards[0]);
  else showLibrary("photos");
  refreshLibraries();
  if (S.info.first_run) openSettings(true);
  listen("open-path", (p) => openPath(p));
  const pending = await invoke("take_pending_open").catch(() => null);
  if (pending) openPath(pending);
  listen("merge-progress", (p) => { if (S.tidy) { S.tidy.progress = p; renderTidyFoot(); } });
  listen("merge-done", onMergeDone);
}

// ---------- sidebar ----------
const ICON = {
  card: '<svg viewBox="0 0 20 20"><path d="M6 2h7l4 4v11a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1Zm2 2v3h1.5V4Zm2.5 0v3H12V4Zm2.5 0v3h1.2l-.2-.2V4Z"/></svg>',
  photos: '<svg viewBox="0 0 20 20"><path d="M3 4h14a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Zm1 10h12l-4-5-3 3.5-2-2Zm3-6.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3Z"/></svg>',
  videos: '<svg viewBox="0 0 20 20"><path d="M3 5h10a1 1 0 0 1 1 1v1.8l3.3-2a.5.5 0 0 1 .7.5v7.4a.5.5 0 0 1-.7.5l-3.3-2V14a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Z"/></svg>',
};

function renderSidebar() {
  const cards = $("#cards");
  cards.replaceChildren(
    ...(S.cards.length
      ? S.cards.map((c) => {
          const cur = S.view.kind === "import" && S.view.root === c.root;
          const n = S.imp && S.imp.card.root === c.root && S.imp.preview ? S.imp.preview.new_shots : null;
          return h("li", {}, h("button", { class: "nav-item", type: "button", "aria-current": cur ? "true" : null, onclick: () => openImport(c) },
            h("span", { html: ICON.card }), h("span", { class: "label" }, c.label),
            n ? h("span", { class: "pill-new num" }, fmtN(n)) : null));
        })
      : [h("li", { class: "nav-empty" }, "Insert a Sony card to import")]),
  );
  const libs = $("#libraries");
  libs.replaceChildren(
    ...["photos", "videos"].map((s) => {
      const p = S.settings?.[s];
      const cur = S.view.kind === "library" && S.view.stream === s && !S.view.day;
      return h("li", {}, h("button", { class: "nav-item", type: "button", "aria-current": cur ? "true" : null, onclick: () => showLibrary(s) },
        h("span", { html: ICON[s] }),
        h("span", { class: "label" }, s === "photos" ? "Photos" : "Videos", h("span", { class: "sub" }, p?.dest || "No folder yet")),
        h("span", { class: "count" }, S.lib[s].length ? fmtN(S.lib[s].reduce((a, d) => a + d.shots, 0)) : "")));
    }),
  );
  // year → day tree for the current library
  const years = $("#years");
  const stream = S.view.kind === "library" ? S.view.stream : null;
  if (!stream || !S.lib[stream].length) { years.replaceChildren(); return; }
  const byYear = groupBy(S.lib[stream], (d) => d.year);
  const openYears = store.get("openYears", []);
  years.replaceChildren(
    ...[...byYear.entries()].map(([y, days], i) => {
      const det = h("details", { class: "year", open: openYears.includes(y) || (i === 0 && !openYears.length) },
        h("summary", {}, y, h("span", { class: "count", style: "margin-left:auto" }, fmtN(days.reduce((a, d) => a + d.shots, 0)))),
        ...days.map((d) => {
          const n = dayName(d.name, false);
          return h("button", { class: "nav-item day", type: "button", title: d.name, "aria-current": S.view.day === d.path ? "true" : null, onclick: () => showDay(stream, d) },
            h("span", { class: "label" }, n.event || n.date), h("span", { class: "count" }, fmtN(d.shots)));
        }));
      det.addEventListener("toggle", () => {
        const o = new Set(store.get("openYears", []));
        det.open ? o.add(y) : o.delete(y);
        store.set("openYears", [...o]);
      });
      return det;
    }),
  );
}
function groupBy(arr, f) {
  const m = new Map();
  for (const x of arr) { const k = f(x); if (!m.has(k)) m.set(k, []); m.get(k).push(x); }
  return m;
}

async function refreshLibraries() {
  for (const s of ["photos", "videos"]) {
    const dest = S.settings?.[s]?.dest;
    S.lib[s] = dest ? await invoke("library_days", { root: dest }).catch(() => []) : [];
  }
  renderSidebar();
  if (S.view.kind === "library" && !S.view.day) renderLibrary();
  findOldImports();
}

// ---------- tidy up: old camera dumps ----------
async function findOldImports() {
  try {
    const found = await invoke("find_old_imports");
    S.old = found;
    const sec = $("#tidy-section");
    sec.hidden = !found.dumps.length;
    const cur = S.view.kind === "tidy";
    $("#tidy").replaceChildren(h("li", {}, h("button", { class: "nav-item", type: "button", "aria-current": cur ? "true" : null, onclick: showTidy },
      h("span", { html: '<svg viewBox="0 0 20 20"><path d="M3 5h5l2 2h7v9H3z" opacity=".35"/><path d="M3 5h5l2 2h7v2H3z"/></svg>' }),
      h("span", { class: "label" }, "Old imports"), h("span", { class: "count" }, fmtN(found.dumps.length)))));
  } catch (e) { console.warn(e); }
}

function showTidy() {
  hideToast();
  S.view = { kind: "tidy" };
  $("#inspector").hidden = true;
  const o = S.old;
  if (!S.tidy) S.tidy = { picked: new Set(o.dumps), exportsPicked: new Set(o.export_folders), lightroom: o.lightroom, summary: null, loading: false, progress: null, done: null, error: null };
  renderSidebar();
  findOldImports();
  renderTidy();
}

function renderTidy() {
  const o = S.old, t = S.tidy, main = $("#main");
  const busy = !!t.progress;
  const bar = h("div", { class: "toolbar" }, h("h1", {}, "Old imports"),
    h("span", { class: "meta" }, `${plural(o.dumps.length, "camera folder")} found`), h("span", { class: "spacer" }));
  const intro = h("p", { class: "lede" },
    "These folders came straight off a camera card. Siftshot can merge them into your library by shot date, put exports beside it, and leave exact duplicates where they are. ",
    o.lightroom ? "Lightroom keeps finding every photo, with your edits." : "");
  const list = h("div", { class: "tidy-list" },
    ...o.dumps.map((d) => {
      const sum = t.summary?.dumps.find((x) => x.path === d);
      const box = h("input", { type: "checkbox", checked: t.picked.has(d), disabled: busy, id: `dump-${d}` });
      box.addEventListener("change", () => { box.checked ? t.picked.add(d) : t.picked.delete(d); t.summary = null; renderTidy(); });
      return h("label", { class: "tidy-row" }, box, h("span", { class: "mono p" }, d),
        sum ? h("span", { class: "num s" }, [`${fmtN(sum.originals)} originals · ${fmtBytes(sum.original_bytes)}`, sum.exports ? `${fmtN(sum.exports)} exports` : null, sum.duplicates ? `${fmtN(sum.duplicates)} duplicates` : null, sum.videos_left ? `${fmtN(sum.videos_left)} videos stay` : null].filter(Boolean).join(" · ")) : null);
    }),
    ...o.export_folders.map((d) => {
      const box = h("input", { type: "checkbox", checked: t.exportsPicked.has(d), disabled: busy });
      box.addEventListener("change", () => { box.checked ? t.exportsPicked.add(d) : t.exportsPicked.delete(d); t.summary = null; renderTidy(); });
      return h("label", { class: "tidy-row" }, box, h("span", { class: "mono p" }, d), h("span", { class: "s" }, "export folders, moved as they are"));
    }));
  const where = h("dl", { class: "kv" },
    h("dt", {}, "Library"), h("dd", { class: "mono" }, o.library || "Set a photo folder in Settings"),
    h("dt", {}, "Exports"), h("dd", { class: "mono" }, o.exports || ""),
    h("dt", {}, "Lightroom"), h("dd", {}, o.catalogs.length
      ? lrSelect(o, t, busy)
      : h("span", { class: "hint" }, "No Lightroom catalog found")));
  const body = h("div", { class: "tidy" }, intro, where, list, h("div", { class: "tidy-plan", id: "tidy-plan" }), h("div", { class: "tidy-foot", id: "tidy-foot" }));
  main.replaceChildren(bar, body);
  renderTidyPlan();
  renderTidyFoot();
}

function lrSelect(o, t, busy) {
  const sel = h("select", { id: "lr-cat", disabled: busy },
    h("option", { value: "" }, "Don't update Lightroom"),
    ...o.catalogs.map((c) => h("option", { value: c, selected: c === t.lightroom }, c)));
  sel.addEventListener("change", () => { t.lightroom = sel.value || null; t.summary = null; renderTidy(); });
  return sel;
}

function renderTidyPlan() {
  const el = $("#tidy-plan"), t = S.tidy;
  if (!el) return;
  if (t.loading) { el.replaceChildren(h("div", { class: "loading small" }, h("div", { class: "spinner" }), "Reading every file and checking for duplicates. On a big drive this takes a few minutes.")); return; }
  if (t.error) { el.replaceChildren(h("p", { class: "why" }, t.error)); return; }
  const m = t.summary;
  if (!m) { el.replaceChildren(); return; }
  const fits = m.library_free == null || m.cross_drive_bytes < m.library_free;
  el.replaceChildren(h("ul", { class: "plan-cards" },
    h("li", {}, h("b", { class: "num" }, fmtN(m.originals)), h("span", {}, `originals → ${plural(m.days, "day folder")} in the library`), h("small", { class: "num" }, fmtBytes(m.original_bytes) + (m.cross_drive_bytes ? ` · ${fmtBytes(m.cross_drive_bytes)} copied from other drives` : " · moved in place"))),
    h("li", {}, h("b", { class: "num" }, fmtN(m.exports)), h("span", {}, "exports → Exports"), h("small", { class: "num" }, fmtBytes(m.export_bytes))),
    h("li", {}, h("b", { class: "num" }, fmtN(m.duplicates)), h("span", {}, "exact duplicates stay where they are"), h("small", { class: "num" }, `${fmtBytes(m.duplicate_bytes)} you can delete later`)),
    m.lightroom ? h("li", { class: m.lightroom_open ? "warn" : "" }, h("b", { class: "num" }, fmtN(m.lightroom_tracked)), h("span", {}, "Lightroom photos relinked"),
      h("small", {}, m.lightroom_open ? "Lightroom is open. Quit it before merging." : "Catalog is backed up first. Undo restores it.")) : null),
    !fits ? h("p", { class: "why" }, `Not enough space: ${fmtBytes(m.cross_drive_bytes)} to copy, ${fmtBytes(m.library_free)} free.`) : null,
    h("details", { class: "sample" }, h("summary", {}, "Examples of where files go"),
      h("ul", { class: "mono" }, ...m.sample.map(([a, b]) => h("li", {}, a, h("br"), h("span", { class: "to" }, "→ ", b))))));
}

function renderTidyFoot() {
  const el = $("#tidy-foot"), t = S.tidy;
  if (!el) return;
  if (t.progress) {
    const p = t.progress, pct = p.files_total ? (p.files_done / p.files_total) * 100 : 0;
    el.replaceChildren(h("div", { class: "progress" },
      h("div", { class: "t" }, h("b", {}, "Merging"), h("span", {}, `${fmtN(p.files_done)} / ${fmtN(p.files_total)} originals`)),
      h("div", { class: "bar" }, h("i", { style: `width:${pct.toFixed(1)}%` })),
      h("div", { class: "cur" }, p.current || "")));
    return;
  }
  if (t.done) {
    const d = t.done;
    el.replaceChildren(
      d.failed ? h("p", { class: "why" }, d.failed)
        : h("div", { class: "summary" }, h("div", { class: "big num" }, fmtN(d.moved + d.exports_moved), h("small", {}, " files merged")),
          h("div", { class: "hint" }, [d.relinked != null ? `${fmtN(d.relinked)} Lightroom photos relinked` : null, d.errors.length ? `${d.errors.length} left in place (see log)` : null].filter(Boolean).join(" · "))),
      d.log ? h("div", { class: "row-btns" },
        h("button", { class: "btn", type: "button", onclick: () => invoke("open_path", { path: S.old.library }) }, "Open library"),
        h("button", { class: "btn ghost", type: "button", onclick: undoMerge }, "Undo merge")) : null);
    return;
  }
  const ready = t.summary && !t.loading;
  el.replaceChildren(h("div", { class: "row-btns" },
    h("button", { class: `btn${ready ? "" : " primary"}`, type: "button", disabled: t.loading || !t.picked.size || !S.old.library, onclick: planTidy }, t.summary ? "Check again" : "Check what would move"),
    ready ? h("button", { class: "btn primary", type: "button", id: "merge-btn", disabled: t.summary.lightroom_open, onclick: confirmMerge }, `Merge ${fmtN(t.summary.originals + t.summary.exports)} files`) : null));
}

async function planTidy() {
  const t = S.tidy, o = S.old;
  t.loading = true; t.error = null; t.summary = null;
  renderTidyPlan(); renderTidyFoot();
  try {
    t.summary = await invoke("plan_old_imports", { dumps: [...t.picked], named: [], exportFolders: [...t.exportsPicked], library: o.library, exports: o.exports, lightroom: t.lightroom });
  } catch (e) { t.error = String(e); }
  t.loading = false;
  if (S.view.kind === "tidy") renderTidy();
}

function confirmMerge() {
  const m = S.tidy.summary;
  const dlg = $("#confirm");
  $("#confirm-form").replaceChildren(
    h("header", {}, h("h1", {}, `Merge ${fmtN(m.originals + m.exports)} files?`),
      h("p", {}, "Originals move into the library by shot date and exports move beside it. Duplicates stay where they are. Every move is logged so you can undo it.")),
    h("div", { class: "body" }, h("ul", { class: "confirm-list" },
      h("li", {}, h("span", { class: "k" }, `${fmtN(m.originals)} originals · ${fmtBytes(m.original_bytes)}`), h("span", { class: "v" }, h("span", { class: "p" }, h("bdi", {}, m.library)))),
      h("li", {}, h("span", { class: "k" }, `${fmtN(m.exports)} exports`), h("span", { class: "v" }, h("span", { class: "p" }, h("bdi", {}, m.exports_root)))),
      m.lightroom ? h("li", {}, h("span", { class: "k" }, `Lightroom: ${fmtN(m.lightroom_tracked)} photos relinked`), h("span", { class: "v" }, h("span", { class: "p" }, h("bdi", {}, m.lightroom)))) : null)),
    h("footer", {}, h("button", { class: "btn", value: "cancel" }, "Cancel"), h("button", { class: "btn primary", value: "go" }, "Merge")));
  dlg.returnValue = "";
  dlg.showModal();
  dlg.addEventListener("close", async () => {
    if (dlg.returnValue !== "go") return;
    try { await invoke("run_merge"); S.tidy.progress = { files_done: 0, files_total: m.originals, current: "Starting…" }; renderTidyFoot(); }
    catch (e) { toast(String(e), true); }
  }, { once: true });
}

async function onMergeDone(d) {
  const t = S.tidy;
  if (!t) return;
  t.progress = null; t.done = d; t.summary = null;
  if (S.view.kind === "tidy") renderTidy();
  toast(d.failed ? d.failed : `Merged ${fmtN(d.moved + d.exports_moved)} files.`, !!d.failed);
  refreshLibraries();
  findOldImports();
}

async function undoMerge() {
  const d = S.tidy.done;
  try {
    const [n, errs] = await invoke("undo_merge", { log: d.log });
    toast(errs.length ? `Moved ${fmtN(n)} files back. ${errs.length} could not be moved.` : `Moved ${fmtN(n)} files back and restored Lightroom.`, !!errs.length);
    S.tidy.done = null;
    refreshLibraries();
    findOldImports().then(() => S.view.kind === "tidy" && renderTidy());
  } catch (e) { toast(String(e), true); }
}

// ---------- toolbar pieces ----------
function zoomControl() {
  const input = h("input", { type: "range", min: 96, max: 360, step: 8, value: S.tile, id: "zoom", "aria-label": "Thumbnail size" });
  input.addEventListener("input", () => {
    S.tile = +input.value;
    document.documentElement.style.setProperty("--tile", `${S.tile}px`);
    store.set("tile", S.tile);
  });
  return h("label", { class: "zoom" }, h("span", {}, "Size"), input);
}
function seg(options, value, onChange, label) {
  return h("div", { class: "seg", role: "group", "aria-label": label },
    ...options.map(([v, text]) => h("button", { type: "button", "aria-pressed": String(v === value), onclick: () => onChange(v) }, text)));
}

// ---------- tiles ----------
function tile(shot, list, index, { dim = false, newDot = false, pick = null } = {}) {
  const badges = {
    "raw+jpeg": ["RAW", "JPG"], raw: ["RAW"], jpeg: ["JPG"], video: ["VIDEO"],
  }[shot.kind] || [];
  const img = imgLoaded(h("img", { src: thumbUrl(shot.thumb, 400), alt: "", loading: "lazy", decoding: "async", draggable: "false" }));
  // Refine the aspect guess from the real preview (crops, 4:3, 1:1, 16:9 stills).
  img.addEventListener("load", () => {
    if (img.naturalWidth && img.naturalHeight) img.parentElement?.style.setProperty("--ar", (img.naturalWidth / img.naturalHeight).toFixed(3));
  }, { once: true });
  return h("button", {
    class: `tile${dim ? " dim" : ""}${pick && !pick.on ? " unpicked" : ""}`, type: "button", "data-id": shot.id, title: `${shot.name} · ${shot.taken.replace("T", " ")}`,
    style: `--ar:${(shot.aspect || 1.5).toFixed(3)}`,
    onclick: () => openViewer(list, index),
  },
    img,
    shot.kind === "video" ? h("span", { class: "video-mark", "aria-hidden": "true" }) : null,
    h("span", { class: "badges" }, ...badges.map((b) => h("span", { class: "badge" }, b))),
    h("span", { class: "name" }, shot.name),
    newDot ? h("span", { class: "state new", title: "New" }) : null,
    pick ? h("span", {
      class: "pick", role: "checkbox", "aria-checked": String(pick.on), "aria-label": `Import ${shot.name}`, title: "Include in import (X)",
      onclick: (e) => { e.stopPropagation(); pick.toggle(); },
    }) : null);
}

// ---------- library ----------
function showLibrary(stream) {
  hideToast();
  S.view = { kind: "library", stream, day: null };
  $("#inspector").hidden = true;
  renderSidebar();
  renderLibrary();
}

function renderLibrary() {
  const { stream } = S.view;
  const p = S.settings?.[stream];
  const days = S.lib[stream];
  const main = $("#main");
  const total = days.reduce((a, d) => a + d.shots, 0);
  const bar = h("div", { class: "toolbar" },
    h("h1", {}, stream === "photos" ? "Photos" : "Videos"),
    h("span", { class: "meta mono" }, p?.dest || ""),
    h("span", { class: "meta num" }, days.length ? `${plural(total, stream === "videos" ? "clip" : "shot")} · ${plural(days.length, "day")}` : ""),
    h("span", { class: "spacer" }),
    p?.dest ? h("button", { class: "btn ghost", type: "button", onclick: () => invoke("open_path", { path: p.dest }) }, "Open folder") : null);
  if (!p?.dest || !days.length) {
    main.replaceChildren(bar, h("div", { class: "empty" },
      h("div", { class: "frame", "aria-hidden": "true" }, h("i"), h("i"), h("i"), h("i")),
      h("h2", {}, p?.dest ? `Nothing in ${stream} yet` : `Choose where ${stream} go`),
      h("p", {}, p?.dest
        ? `Insert a Sony card and Siftshot will offer to import it into ${p.dest}, one folder per shooting day.`
        : "Open Settings to pick a folder. Siftshot files everything by the day it was shot."),
      !p?.dest ? h("button", { class: "btn primary", type: "button", onclick: () => openSettings(false) }, "Open Settings") : null));
    return;
  }
  const grid = h("div", { class: "cards" });
  for (const [year, list] of groupBy(days, (d) => d.year)) {
    grid.append(h("h2", { class: "year-title" }, year));
    for (const d of list) {
      grid.append(h("button", { class: "day-card", type: "button", onclick: () => showDay(stream, d) },
        h("div", { class: "cover" }, d.cover ? imgLoaded(h("img", { src: thumbUrl(d.cover, 520), alt: "", loading: "lazy", decoding: "async" })) : null),
        ...dayCardText(d)));
    }
  }
  main.replaceChildren(bar, grid);
  main.scrollTop = 0;
}

// "2026-11-08 Fiesta del Sol" → title "Fiesta del Sol", date line "Sun 8 Nov · 12 shots".
function dayCardText(d) {
  const m = /^(\d{4}-\d{2}-\d{2})[ _-]*(.*)$/.exec(d.name);
  const count = plural(d.shots, S.view.stream === "videos" ? "clip" : "shot");
  if (!m) return [h("span", { class: "t" }, d.name), h("span", { class: "s" }, count)];
  const date = new Date(m[1] + "T00:00:00").toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
  return [h("span", { class: "t" }, m[2] || date), h("span", { class: "s" }, `${m[2] ? `${date} · ` : `${m[1]} · `}${count}`)];
}

// Open a file or folder from Explorer or a siftshot:// link: its day, then the photo in the loupe.
async function openPath(path) {
  await invoke("take_pending_open").catch(() => null);
  const isFile = /\.[A-Za-z0-9]{2,5}$/.test(path);
  const dir = isFile ? path.replace(/[\\/][^\\/]+$/, "") : path;
  const norm = (p) => p.replace(/[\\/]+$/, "").toLowerCase();
  if (!S.lib.photos.length && !S.lib.videos.length) await refreshLibraries();
  let stream = "photos", day = null;
  for (const st of ["photos", "videos"]) {
    const d = S.lib[st].find((x) => norm(x.path) === norm(dir));
    if (d) { stream = st; day = d; break; }
  }
  // Not in the library: show the folder as it is.
  if (!day) day = { name: dir.split(/[\\/]/).pop() || dir, path: dir, shots: 0, outside: true };
  const shots = await showDay(stream, day);
  if (isFile && shots) {
    const i = shots.findIndex((s) => s.files.some((f) => norm(f.path) === norm(path)));
    if (i >= 0) openViewer(shots, i);
  }
}

async function showDay(stream, day) {
  hideToast();
  S.view = { kind: "library", stream, day: day.path };
  $("#inspector").hidden = true;
  renderSidebar();
  const main = $("#main");
  const back = h("button", { class: "btn ghost", type: "button", onclick: () => showLibrary(stream) }, "‹ All days");
  const dn = dayName(day.name);
  const bar = h("div", { class: "toolbar" }, back, h("h1", {}, dn.event || dn.date, dn.event ? h("span", { class: "sub-title" }, ` · ${dn.date}`) : null),
    h("span", { class: "meta num" }, `${fmtN(day.shots)} ${day.shots === 1 ? "shot" : "shots"}`),
    h("span", { class: "spacer" }), zoomControl(),
    h("button", { class: "btn ghost", type: "button", onclick: () => invoke("open_path", { path: day.path }) }, "Open folder"));
  main.replaceChildren(bar, h("div", { class: "loading" }, h("div", { class: "spinner" }), "Reading folder…"));
  const shots = await invoke("library_day", { path: day.path }).catch((e) => { toast(String(e), true); return []; });
  if (S.view.day !== day.path) return null;
  if (day.outside) bar.querySelector(".meta").textContent = `${plural(shots.length, "shot")} · not in your library`;
  const grid = h("div", { class: "grid" }, ...shots.map((s, i) => tile(s, shots, i)));
  main.replaceChildren(bar, h("div", { class: "days" }, h("div", { style: "height:14px" }), grid),
    h("div", { class: "keys", style: "padding: 0 24px 24px" }, h("span", {}, h("kbd", {}, "← → ↑ ↓"), " move"), h("span", {}, h("kbd", {}, "Space"), " view"), h("span", {}, h("kbd", {}, "Esc"), " close")));
  main.scrollTop = 0;
  return shots;
}

// ---------- import ----------
async function openImport(card) {
  hideToast();
  if (S.imp && S.imp.card.root === card.root && S.imp.progress) {
    S.view = { kind: "import", root: card.root };
    renderSidebar(); renderImport(); renderInspector();
    return;
  }
  S.view = { kind: "import", root: card.root };
  S.imp = { card, work: clone(S.settings), preview: null, remember: true, filter: "all", loading: true, progress: null, done: null, error: null,
    sel: null, /* Set of shot ids to import; null until the first preview */ names: {} /* day → shoot name */ };
  renderSidebar();
  renderImport();
  renderInspector();
  await loadPreview(true);
}

let previewSeq = 0;
async function loadPreview(rescan = false) {
  const imp = S.imp;
  if (!imp) return;
  const seq = ++previewSeq;
  imp.loading = true;
  renderInspector();
  try {
    const p = await invoke("preview_import", { root: imp.card.root, settings: imp.work, rescan });
    if (seq !== previewSeq || S.imp !== imp) return;
    imp.preview = p;
    imp.error = null;
    // Keep the user's ticks; newly-new shots start ticked.
    const newIds = p.days.flatMap((d) => d.shots).filter((x) => x.status === "new").map((x) => x.id);
    if (!imp.sel) imp.sel = new Set(newIds);
    else { const prev = imp.seenNew || new Set(); for (const id of newIds) if (!prev.has(id)) imp.sel.add(id); }
    imp.seenNew = new Set(newIds);
  } catch (e) {
    if (seq !== previewSeq) return;
    imp.error = String(e);
  }
  imp.loading = false;
  renderSidebar();
  if (S.view.kind === "import") { renderImport(); renderInspector(); }
}

function renderImport() {
  const imp = S.imp;
  const main = $("#main");
  const p = imp.preview;
  const filters = [["all", "All"], ["new", "New"], ["imported", "Already in library"]];
  const flow = ["photos", "videos"].filter((st) => imp.work[st].enabled && imp.work[st].dest)
    .map((st) => h("span", { class: "flow-dest", title: imp.work[st].dest }, h("b", {}, st === "photos" ? "Photos" : "Videos"), " ", shortPath(imp.work[st].dest),
      imp.work[st].backup ? h("span", { class: "flow-backup" }, ` + ${shortPath(imp.work[st].backup)}`) : null));
  const bar = h("div", { class: "toolbar" },
    h("h1", {}, imp.card.label),
    p ? h("span", { class: "meta num" }, `${fmtN(p.total_shots)} shots · ${fmtN(p.new_shots)} new`) : null,
    flow.length ? h("span", { class: "flow" }, h("span", { class: "arrow", "aria-hidden": "true" }, "→"), ...flow) : null,
    h("span", { class: "spacer" }),
    seg(filters, imp.filter, (v) => { imp.filter = v; renderImport(); }, "Show"),
    zoomControl());
  if (!p) {
    main.replaceChildren(bar, imp.error
      ? h("div", { class: "empty" }, h("h2", {}, "Couldn't read this card"), h("p", {}, imp.error))
      : h("div", { class: "loading" }, h("div", { class: "spinner" }), "Reading the card…"));
    return;
  }
  const keep = (s) => imp.filter === "all" || (imp.filter === "new" ? s.status === "new" : s.status !== "new");
  const flat = [];
  const sections = [];
  for (const d of p.days) {
    const shots = d.shots.filter(keep);
    if (!shots.length) continue;
    const nNew = shots.filter((s) => s.status === "new").length;
    const targets = [...new Set(shots.filter((s) => s.target).map((s) => s.target))];
    const start = flat.length;
    flat.push(...shots);
    const newIds = shots.filter((s) => s.status === "new").map((s) => s.id);
    const nSel = newIds.filter((id) => imp.sel?.has(id)).length;
    const dayBox = newIds.length ? h("span", {
      class: "pick day-pick", role: "checkbox", "aria-checked": nSel === newIds.length ? "true" : nSel ? "mixed" : "false",
      "aria-label": `Import all new shots from ${d.day}`, tabindex: "0",
      onclick: () => setDay(newIds, nSel !== newIds.length),
      onkeydown: (e) => { if (e.key === " " || e.key === "Enter") { e.preventDefault(); setDay(newIds, nSel !== newIds.length); } },
    }) : null;
    // Name the shoot: only for a day folder that doesn't exist yet (existing folders are never renamed).
    const base = d.folder || targets[0] || "";
    let nameField = null, chip = null;
    if (newIds.length && base) {
      if (d.folder_exists) {
        chip = h("span", { class: "dest-chip", title: "This day already has a folder in your library" }, h("b", {}, "→ "), base);
      } else {
        chip = h("span", { class: "dest-chip" }, h("b", {}, "→ "), h("span", { class: "chip-path" }, chipPath(base, imp.names[d.day])));
        nameField = h("input", { class: "shoot-name", type: "text", id: `name-${d.day}`, placeholder: "Name this shoot", value: imp.names[d.day] || "", maxlength: "80", spellcheck: "false",
          "aria-label": `Name for ${d.day}` });
        nameField.addEventListener("input", () => {
          imp.names[d.day] = nameField.value;
          chip.querySelector(".chip-path").textContent = chipPath(base, nameField.value);
        });
      }
    } else if (!newIds.length && targets.length === 0) {
      chip = null;
    }
    sections.push(h("section", { class: "day" },
      h("header", { class: "day-head" },
        dayBox,
        h("h2", {}, dayName(d.day).date),
        h("span", { class: "meta" }, `${plural(shots.length, "shot")}${newIds.length && newIds.length !== shots.length ? ` · ${fmtN(newIds.length)} new` : ""}${!newIds.length ? " · already in library" : ""}`),
        nameField, chip),
      h("div", { class: "grid" }, ...shots.map((s, i) => tile(s, flat, start + i, {
        dim: s.status !== "new",
        pick: s.status === "new" ? { on: imp.sel?.has(s.id), toggle: () => toggleShot(s.id) } : null,
      })))));
  }
  const body = sections.length ? h("div", { class: "days" }, ...sections)
    : h("div", { class: "empty" }, h("h2", {}, imp.filter === "new" ? "Nothing new on this card" : "Nothing to show"),
        h("p", {}, imp.filter === "new" ? "Every shot on this card is already in your library. You can reformat it in the camera." : "Try another filter."));
  const top = $("#main").scrollTop;
  main.replaceChildren(bar, body);
  main.scrollTop = top;
}

// "F:\\Photos" stays; "C:\\Users\\me\\Pictures\\Siftshot" → "…\\Pictures\\Siftshot".
function shortPath(p) {
  const parts = p.split(/[\\/]/).filter(Boolean);
  return parts.length <= 3 ? p : `…${p.includes("\\") ? "\\" : "/"}${parts.slice(-2).join(p.includes("\\") ? "\\" : "/")}`;
}

function chipPath(base, name) {
  const n = (name || "").replace(/[<>:"/\\|?*]/g, "").trim();
  return n ? `${base} ${n}` : base;
}
function toggleShot(id) {
  const imp = S.imp;
  if (!imp?.sel || imp.progress) return;
  imp.sel.has(id) ? imp.sel.delete(id) : imp.sel.add(id);
  refreshPicks();
}
function setDay(ids, on) {
  const imp = S.imp;
  if (!imp?.sel || imp.progress) return;
  for (const id of ids) on ? imp.sel.add(id) : imp.sel.delete(id);
  refreshPicks();
}
// Update ticks and totals in place (keeps scroll, focus and typed shoot names).
function refreshPicks() {
  const imp = S.imp;
  for (const sec of document.querySelectorAll("#main section.day")) {
    const boxes = [...sec.querySelectorAll(".tile .pick")];
    let on = 0;
    for (const b of boxes) {
      const id = b.closest(".tile").dataset.id;
      const v = imp.sel.has(id);
      on += v;
      b.setAttribute("aria-checked", String(v));
      b.closest(".tile").classList.toggle("unpicked", !v);
    }
    const dp = sec.querySelector(".day-pick");
    if (dp) dp.setAttribute("aria-checked", on === boxes.length ? "true" : on ? "mixed" : "false");
  }
  renderInspectorFoot();
}

// Inspector: the live preset for this import.
function renderInspector() {
  const ins = $("#inspector");
  const imp = S.imp;
  if (S.view.kind !== "import" || !imp) { ins.hidden = true; return; }
  ins.hidden = false;
  const p = imp.preview;
  const busy = !!imp.progress;
  const after = h("section", { class: "group" },
    h("div", { class: "group-head" }, h("h2", {}, "After copying")),
    switchRow("imp-verify", "Verify every copy", "Re-reads each file and compares checksums with the card.", imp.work.verify, busy, (v) => { imp.work.verify = v; renderInspectorFoot(); }),
    switchRow("imp-eject", "Eject the card", "Only after everything copied and verified cleanly.", imp.work.eject, busy, (v) => { imp.work.eject = v; }));
  const scroll = h("div", { class: "scroll" },
    streamGroup("photos", imp.work, p?.photos, busy, () => loadPreview(false)),
    streamGroup("videos", imp.work, p?.videos, busy, () => loadPreview(false)),
    after);
  ins.replaceChildren(scroll, h("div", { class: "foot", id: "ins-foot" }));
  renderInspectorFoot();
}

function streamGroup(stream, work, sum, busy, changed) {
  const pr = work[stream];
  const isPhotos = stream === "photos";
  const found = sum?.found ?? 0;
  const g = h("section", { class: `group${pr.enabled ? "" : " off"}` });
  const toggle = h("input", { type: "checkbox", id: `imp-${stream}-on`, checked: pr.enabled, disabled: busy });
  toggle.addEventListener("change", async () => {
    pr.enabled = toggle.checked;
    if (pr.enabled && !pr.dest) await chooseDest(stream, pr);
    changed();
  });
  g.append(h("div", { class: "group-head" },
    h("h2", {}, isPhotos ? "Photos" : "Videos", h("span", { class: "hint num" }, sum ? `${fmtN(found)} files on card` : "")),
    h("label", { class: "switch", title: `Import ${stream}` }, toggle)));
  g.append(h("div", { class: "row" }, h("span", { class: "lbl" }, "Destination"), destButton(stream, pr, busy, changed)));
  const compOpts = isPhotos ? [[true, "RAW + JPEG"], [false, "RAW only"]] : [[true, "Clips + XML"], [false, "Clips only"]];
  g.append(h("div", { class: "row" },
    h("span", { class: "lbl" }, isPhotos ? "Camera JPEGs" : "Sony XML sidecars"),
    seg(compOpts, pr.keep_companions, (v) => { if (busy) return; pr.keep_companions = v; changed(); }, "Companions"),
    h("span", { class: "hint" }, isPhotos ? "JPEGs without a RAW are always kept." : "Metadata Catalyst, Resolve and Premiere can read.")));
  g.append(h("div", { class: "row" }, h("label", { for: `imp-${stream}-layout` }, "Folders"), layoutSelect(`imp-${stream}-layout`, pr, busy, changed)));
  g.append(backupRow(stream, pr, busy, changed));
  if (sum && pr.enabled && pr.dest) g.append(meter(sum));
  if (sum && pr.enabled && pr.backup && sum.backup_free_bytes != null) g.append(meter({ ...sum, free_bytes: sum.backup_free_bytes, fits: sum.backup_free_bytes > sum.new_bytes }, "Backup"));
  return g;
}

function switchRow(id, label, hint, on, busy, set) {
  const input = h("input", { type: "checkbox", id, checked: on, disabled: busy });
  input.addEventListener("change", () => set(input.checked));
  return h("div", { class: "switch-row" }, h("label", { for: id }, h("span", {}, label), h("span", { class: "hint" }, hint)), h("span", { class: "switch" }, input));
}

function backupRow(stream, pr, busy, changed) {
  const pick = async () => {
    const picked = await invoke("pick_folder", { title: `Back up ${stream} to…`, start: pr.backup || null });
    if (picked) { pr.backup = picked; changed(); }
  };
  if (!pr.backup) {
    return h("div", { class: "row" }, h("span", { class: "lbl" }, "Backup copy"),
      h("button", { class: "path unset", type: "button", disabled: busy, onclick: pick }, h("span", { class: "p" }, "Add a backup drive…"), h("span", { class: "c" }, "Add")));
  }
  return h("div", { class: "row" }, h("span", { class: "lbl" }, "Backup copy (same day folders)"),
    h("div", { class: "path-pair" },
      h("button", { class: "path", type: "button", disabled: busy, title: pr.backup, onclick: pick }, h("span", { class: "p" }, h("bdi", {}, pr.backup)), h("span", { class: "c" }, "Change")),
      h("button", { class: "btn ghost icon", type: "button", disabled: busy, title: "Stop backing up", "aria-label": "Remove backup", onclick: () => { pr.backup = null; changed(); } }, "×")));
}

function destButton(stream, pr, busy, changed) {
  return h("button", { class: `path${pr.dest ? "" : " unset"}`, type: "button", disabled: busy, title: pr.dest || "",
    onclick: async () => { if (await chooseDest(stream, pr)) changed(); } },
    h("span", { class: "p" }, pr.dest ? h("bdi", {}, pr.dest) : "Choose a folder…"), h("span", { class: "c" }, "Change"));
}
async function chooseDest(stream, pr) {
  const picked = await invoke("pick_folder", { title: `Where should ${stream} go?`, start: pr.dest });
  if (picked) { pr.dest = picked; pr.enabled = true; return true; }
  if (!pr.dest) pr.enabled = false;
  return false;
}
function layoutSelect(id, pr, busy, changed) {
  const opts = LAYOUTS.some(([v]) => v === pr.layout) ? LAYOUTS : [...LAYOUTS, [pr.layout, pr.layout]];
  const sel = h("select", { id, disabled: busy }, ...opts.map(([v, ex]) => h("option", { value: v, selected: v === pr.layout }, ex)));
  sel.addEventListener("change", () => { pr.layout = sel.value; changed(); });
  return sel;
}
function meter(sum, label = "") {
  const free = sum.free_bytes;
  if (free == null) return h("div", { class: "hint num" }, `${fmtN(sum.new_files)} new files · ${fmtBytes(sum.new_bytes)}`);
  const pct = Math.min(100, (sum.new_bytes / Math.max(free, 1)) * 100);
  return h("div", { class: `meter${sum.fits ? "" : " over"}` },
    h("div", { class: "bar" }, h("i", { class: "add", style: `width:${pct}%` })),
    h("div", { class: "t" }, h("span", {}, label ? `${label}: ${fmtBytes(sum.new_bytes)}` : `${fmtN(sum.new_files)} new · ${fmtBytes(sum.new_bytes)}`),
      h("span", {}, sum.fits ? `${fmtBytes(free)} free` : `Only ${fmtBytes(free)} free`)));
}

function renderInspectorFoot() {
  const foot = $("#ins-foot");
  const imp = S.imp;
  if (!foot || !imp) return;
  const p = imp.preview;
  if (imp.progress) {
    const pr = imp.progress;
    const pct = pr.bytes_total ? (pr.bytes_done / pr.bytes_total) * 100 : 0;
    foot.replaceChildren(h("div", { class: "progress" },
      h("div", { class: "t" }, h("b", {}, "Importing"), h("span", {}, `${fmtN(pr.files_done)} / ${fmtN(pr.files_total)} files`)),
      h("div", { class: "bar" }, h("i", { style: `width:${pct.toFixed(1)}%` })),
      h("div", { class: "t" }, h("span", {}, `${fmtBytes(pr.bytes_done)} of ${fmtBytes(pr.bytes_total)}`), h("span", {}, `${Math.floor(pct)}%`)),
      h("div", { class: "cur" }, pr.current || "")),
      h("button", { class: "btn", type: "button", onclick: () => invoke("cancel_import") }, "Cancel import"));
    return;
  }
  if (imp.done) {
    const d = imp.done;
    foot.replaceChildren(h("div", { class: "summary" },
      h("div", { class: "big num" }, fmtN(d.copied), h("small", {}, d.copied === 1 ? " file imported" : " files imported")),
      h("div", { class: "hint num" }, [fmtBytes(d.bytes),
        d.verified ? `${fmtN(d.verified)} checksums verified` : null,
        d.backed_up ? `${fmtN(d.backed_up)} backed up` : null,
        d.ejected ? "card ejected, safe to remove" : null,
        d.errors.length ? `${d.errors.length} failed (insert again to retry)` : null,
        d.cancelled ? "cancelled" : null].filter(Boolean).join(" · "))),
      d.folders.length ? h("button", { class: "btn", type: "button", onclick: () => invoke("open_path", { path: d.folders[0] }) }, "Open folder") : null);
    return;
  }
  const chosen = selectedTotals();
  const nPh = chosen.photos.files, nVi = chosen.videos.files;
  const bytes = chosen.photos.bytes + chosen.videos.bytes;
  const fits = !p || ((!imp.work.photos.enabled || p.photos.fits) && (!imp.work.videos.enabled || p.videos.fits));
  const n = nPh + nVi;
  const remember = h("input", { type: "checkbox", id: "remember", checked: imp.remember });
  remember.addEventListener("change", () => (imp.remember = remember.checked));
  const short = ["photos", "videos"].filter((s) => p && imp.work[s].enabled && !p[s].fits);
  const label = imp.loading ? "Checking what's new…" : !n ? (p && p.new_shots ? "No shots ticked" : "Nothing new to import")
    : short.length ? `Not enough space for ${short.join(" and ")}` : `Import ${fmtN(n)} files · ${fmtBytes(bytes)}`;
  foot.replaceChildren(
    short.length && !imp.loading ? h("span", { class: "why" }, `Choose a destination with more room, or switch ${short.join(" and ")} off for this import.`) : null,
    h("label", { class: "check" }, remember, "Save these choices as my preset"),
    h("button", { class: "btn primary big", type: "button", id: "import-btn", disabled: imp.loading || !n || !fits, onclick: confirmImport }, label));
}

function selectedTotals() {
  const imp = S.imp, out = { photos: { files: 0, bytes: 0, shots: 0 }, videos: { files: 0, bytes: 0, shots: 0 } };
  if (!imp?.preview) return out;
  for (const d of imp.preview.days) for (const x of d.shots) {
    if (x.status !== "new" || !imp.sel?.has(x.id) || !imp.work[x.stream].enabled) continue;
    out[x.stream].files += x.new_files; out[x.stream].bytes += x.new_bytes; out[x.stream].shots++;
  }
  return out;
}

async function confirmImport() {
  const imp = S.imp;
  const p = imp.preview;
  if (!S.settings.confirm) return runImport();
  const t = selectedTotals();
  const items = [];
  for (const st of ["photos", "videos"]) {
    if (!imp.work[st].enabled || !t[st].files) continue;
    items.push(h("li", {}, h("span", { class: "k" }, `${st === "photos" ? "Photos" : "Videos"}: ${plural(t[st].shots, st === "photos" ? "shot" : "clip")} · ${plural(t[st].files, "file")} · ${fmtBytes(t[st].bytes)}`),
      h("span", { class: "v" }, h("span", { class: "p", title: p[st].dest }, h("bdi", {}, p[st].dest))),
      imp.work[st].backup ? h("span", { class: "v" }, h("span", {}, "Backup"), h("span", { class: "p", title: imp.work[st].backup }, h("bdi", {}, imp.work[st].backup))) : null));
  }
  const after = [imp.work.verify ? "Every copy is re-read and checksum-verified." : "Copies are size-checked (verification is off).",
    imp.work.eject ? "The card is ejected when everything has copied cleanly." : null].filter(Boolean).join(" ");
  const dlg = $("#confirm");
  $("#confirm-form").replaceChildren(
    h("header", {}, h("h1", {}, `Import from ${imp.card.label}?`), h("p", {}, `Files are copied. The card isn't changed. ${after}`)),
    h("div", { class: "body" }, h("ul", { class: "confirm-list" }, ...items)),
    h("footer", {}, h("button", { class: "btn", value: "cancel" }, "Cancel"), h("button", { class: "btn primary", value: "go", autofocus: true }, "Import")));
  dlg.returnValue = "";
  dlg.showModal();
  dlg.addEventListener("close", () => { if (dlg.returnValue === "go") runImport(); }, { once: true });
}

async function runImport() {
  const imp = S.imp;
  try {
    const allNew = imp.preview.days.flatMap((d) => d.shots).filter((x) => x.status === "new");
    const selection = allNew.every((x) => imp.sel.has(x.id)) ? null : [...imp.sel];
    const dayNames = Object.fromEntries(Object.entries(imp.names).filter(([, v]) => v.trim()));
    await invoke("start_import", { root: imp.card.root, settings: imp.work, remember: imp.remember, selection, dayNames });
    if (imp.remember) { S.settings = clone(imp.work); renderSidebar(); }
    imp.progress = { files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, current: "Preparing…" };
    imp.done = null;
    renderInspector();
  } catch (e) { toast(String(e), true); }
}

async function onImportDone(d) {
  const imp = S.imp;
  if (imp && imp.card.root === d.root) {
    imp.progress = null;
    imp.done = d;
  }
  toast(d.errors.length ? `Imported ${fmtN(d.copied)} files. ${d.errors.length} failed.` : `Imported ${fmtN(d.copied)} files (${fmtBytes(d.bytes)}).`, !!d.errors.length,
    d.folders.length ? ["Open folder", () => invoke("open_path", { path: d.folders[0] })] : null);
  await refreshLibraries();
  if (imp && S.imp === imp) { await loadPreview(false); imp.done = d; renderInspectorFoot(); }
}

// ---------- keyboard: arrows move between shots, Space/Enter opens ----------
document.addEventListener("keydown", (e) => {
  if (!$("#viewer").hidden || document.querySelector("dialog[open]") || e.target.matches?.("input, select, textarea")) return;
  const cur = document.activeElement?.closest?.(".tile");
  // Space / Enter / E on a shot opens it in the loupe (Lightroom: E).
  if (cur && (e.key === "e" || e.key === "E")) { e.preventDefault(); cur.click(); return; }
  const tiles = [...document.querySelectorAll("#main .tile")];
  if (cur && (e.key === "x" || e.key === "X") && cur.querySelector(".pick")) { e.preventDefault(); toggleShot(cur.dataset.id); return; }
  if (!tiles.length || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) return;
  e.preventDefault();
  if (!cur) { tiles[0].focus(); return; }
  const i = tiles.indexOf(cur);
  if (e.key === "ArrowLeft") return tiles[Math.max(0, i - 1)].focus();
  if (e.key === "ArrowRight") return tiles[Math.min(tiles.length - 1, i + 1)].focus();
  // Up/down: nearest tile horizontally in the previous/next row.
  const r = cur.getBoundingClientRect(), cx = r.left + r.width / 2;
  const down = e.key === "ArrowDown";
  const rows = tiles.filter((t) => { const b = t.getBoundingClientRect(); return down ? b.top > r.bottom - 2 : b.bottom < r.top + 2; });
  if (!rows.length) return;
  const edge = down ? Math.min(...rows.map((t) => t.getBoundingClientRect().top)) : Math.max(...rows.map((t) => t.getBoundingClientRect().top));
  const row = rows.filter((t) => Math.abs(t.getBoundingClientRect().top - edge) < 4);
  row.sort((a, b) => Math.abs(a.getBoundingClientRect().left + a.offsetWidth / 2 - cx) - Math.abs(b.getBoundingClientRect().left + b.offsetWidth / 2 - cx));
  row[0].focus();
  row[0].scrollIntoView({ block: "nearest" });
});

// ---------- loupe + filmstrip ----------
let filmOn = store.get("filmstrip", true);
function setupViewer() {
  $("#viewer-img").addEventListener("click", toggleZoom);
  $("#viewer-close").addEventListener("click", closeViewer);
  $("#viewer-prev").addEventListener("click", () => stepViewer(-1));
  $("#viewer-next").addEventListener("click", () => stepViewer(1));
  $("#filmstrip-toggle").addEventListener("click", toggleFilmstrip);
  document.addEventListener("keydown", (e) => {
    if ($("#viewer").hidden || document.querySelector("dialog[open]") || e.target.matches?.("input, select, textarea")) return;
    if (e.key === "Escape" || e.key === "g" || e.key === "G") { e.preventDefault(); if (e.key === "Escape" && unzoom()) return; closeViewer(); }
    else if (e.key === "ArrowLeft") { e.preventDefault(); stepViewer(-1); }
    else if (e.key === "ArrowRight") { e.preventDefault(); stepViewer(1); }
    else if (e.key === "F6") { e.preventDefault(); toggleFilmstrip(); }
    else if ((e.key === "x" || e.key === "X") && S.viewer) { const s = S.viewer.list[S.viewer.index]; if (s.status === "new") { toggleShot(s.id); renderFilmSel(); } }
  });
}
function toggleFilmstrip() {
  filmOn = !filmOn;
  store.set("filmstrip", filmOn);
  $("#filmstrip").hidden = !filmOn;
  $("#filmstrip-toggle").setAttribute("aria-pressed", String(filmOn));
}

// Click the photo to see it at 100% (the full-size preview); click or Esc to fit again.
function toggleZoom(e) {
  const v = S.viewer, stage = $(".viewer-stage"), img = $("#viewer-img");
  if (!v || v.list[v.index].kind === "video") return;
  if (stage.classList.contains("zoomed")) { unzoom(); return; }
  const r = img.getBoundingClientRect();
  const fx = (e.clientX - r.left) / r.width, fy = (e.clientY - r.top) / r.height;
  const shot = v.list[v.index];
  const full = new Image();
  full.src = thumbUrl(shot.view, 8192);
  stage.classList.add("zoomed", "loading");
  full.onload = () => {
    if (S.viewer?.list[S.viewer.index] !== shot) return;
    img.src = full.src;
    stage.classList.remove("loading");
    requestAnimationFrame(() => {
      stage.scrollLeft = fx * img.naturalWidth - stage.clientWidth / 2;
      stage.scrollTop = fy * img.naturalHeight - stage.clientHeight / 2;
    });
  };
}
function unzoom() {
  const stage = $(".viewer-stage");
  if (!stage.classList.contains("zoomed")) return false;
  stage.classList.remove("zoomed", "loading");
  renderViewer();
  return true;
}

let viewerReturn = null;
function openViewer(list, index) {
  viewerReturn = document.activeElement;
  $("#toast").hidden = true;
  S.viewer = { list, index };
  const show = () => {
    $("#viewer").hidden = false;
    $("#filmstrip").hidden = !filmOn;
    $("#filmstrip-toggle").setAttribute("aria-pressed", String(filmOn));
    buildFilmstrip();
    renderViewer();
  };
  if (document.startViewTransition && !matchMedia("(prefers-reduced-motion: reduce)").matches) document.startViewTransition(show);
  else show();
}
function closeViewer() {
  const idx = S.viewer?.index;
  const hide = () => {
    $("#viewer").hidden = true;
    $(".viewer-stage").classList.remove("zoomed", "loading");
    S.viewer = null;
    // Return to the grid on the shot you were looking at.
    const tiles = [...document.querySelectorAll("#main .tile")];
    const back = (idx != null && tiles[idx]) || viewerReturn;
    back?.focus?.();
    back?.scrollIntoView?.({ block: "nearest" });
  };
  if (document.startViewTransition && !matchMedia("(prefers-reduced-motion: reduce)").matches) document.startViewTransition(hide);
  else hide();
}
function stepViewer(d) {
  const v = S.viewer;
  if (!v) return;
  $(".viewer-stage").classList.remove("zoomed", "loading");
  v.index = (v.index + d + v.list.length) % v.list.length;
  renderViewer();
}

function buildFilmstrip() {
  const v = S.viewer, strip = $("#filmstrip");
  strip.replaceChildren(...v.list.map((shot, i) => {
    const img = h("img", { src: thumbUrl(shot.thumb, 240), alt: "", loading: "lazy", decoding: "async", draggable: "false" });
    img.addEventListener("load", () => { if (img.naturalWidth) img.parentElement?.style.setProperty("--ar", (img.naturalWidth / img.naturalHeight).toFixed(3)); }, { once: true });
    return h("button", {
      class: `film${shot.status && shot.status !== "new" ? " dim" : ""}`, type: "button", role: "option", tabindex: "-1",
      style: `--ar:${(shot.aspect || 1.5).toFixed(3)}`, title: shot.name, "aria-selected": "false",
      onclick: () => { S.viewer.index = i; $(".viewer-stage").classList.remove("zoomed", "loading"); renderViewer(); },
    }, img);
  }));
  strip.onwheel = (e) => { if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) { strip.scrollLeft += e.deltaY; e.preventDefault(); } };
}
function renderFilmSel() {
  const v = S.viewer, films = $("#filmstrip").children;
  for (let i = 0; i < films.length; i++) {
    const shot = v.list[i];
    films[i].setAttribute("aria-selected", String(i === v.index));
    films[i].classList.toggle("dim", !!shot.status && (shot.status !== "new" || (S.imp?.sel && !S.imp.sel.has(shot.id))));
  }
  const cur = films[v.index];
  if (cur) {
    const strip = $("#filmstrip");
    strip.scrollLeft = cur.offsetLeft - strip.clientWidth / 2 + cur.offsetWidth / 2;
  }
}

async function renderViewer() {
  const v = S.viewer;
  const shot = v.list[v.index];
  const img = $("#viewer-img");
  img.src = thumbUrl(shot.thumb, 400); // instant from cache, then sharpen
  const big = new Image();
  big.src = thumbUrl(shot.kind === "video" ? shot.thumb : shot.view, 2560);
  big.onload = () => { if (S.viewer && S.viewer.list[S.viewer.index] === shot) img.src = big.src; };
  for (const n of [1, -1]) {
    const o = v.list[(v.index + n + v.list.length) % v.list.length];
    if (o) new Image().src = thumbUrl(o.kind === "video" ? o.thumb : o.view, 2560);
  }
  renderFilmSel();
  $("#viewer-title").textContent = `${shot.name}  ·  ${v.index + 1} of ${fmtN(v.list.length)}`;
  const info = $("#viewer-info");
  const size = shot.files.reduce((a, f) => a + f.size, 0);
  info.replaceChildren(
    h("span", { class: "exif num" }, h("span", {}, shot.taken.replace("T", " ")), h("span", {}, shot.files.map((f) => f.name.split(".").pop().toUpperCase()).join(" + ")), h("span", {}, fmtBytes(size))),
    h("span", { class: "exif", id: "viewer-exif" }),
    shot.kind !== "video" ? h("span", { class: "look", title: shot.kind === "raw" ? "The camera's own rendering, from the preview built into the RAW. Lightroom renders the RAW its own way." : "The camera's own JPEG rendering." }, "In-camera colour") : null,
    h("span", { class: "spacer" }),
    shot.kind !== "video" ? h("span", { class: "hint" }, "Click to zoom 100%") : null,
    h("button", { class: "btn", type: "button", onclick: () => invoke("reveal", { path: shot.thumb }) }, "Show in folder"));
  if (shot.kind !== "video") {
    const m = await invoke("exif", { path: shot.thumb }).catch(() => null);
    if (!m || S.viewer?.list[S.viewer.index] !== shot) return;
    const parts = [];
    if (m.model) parts.push(["", m.model]);
    if (m.lens) parts.push(["", m.lens]);
    if (m.focal) parts.push(["", `${Math.round(m.focal)} mm`]);
    if (m.aperture) parts.push(["f/", (+m.aperture.toFixed(1)).toString()]);
    if (m.shutter) parts.push(["", m.shutter >= 1 ? `${+m.shutter.toFixed(1)} s` : `1/${Math.round(1 / m.shutter)} s`]);
    if (m.iso) parts.push(["ISO ", String(m.iso)]);
    $("#viewer-exif").replaceChildren(...parts.map(([pre, val]) => h("span", {}, pre, h("b", {}, val))));
  }
}

// ---------- settings / first run ----------
function openSettings(firstRun) {
  const work = clone(firstRun ? S.info.defaults : S.settings);
  const dlg = $("#settings");
  const form = $("#settings-form");
  const autostart = h("input", { type: "checkbox", id: "set-autostart", checked: S.info.autostart });
  const confirm = h("input", { type: "checkbox", id: "set-confirm", checked: work.confirm });
  const verifyBox = h("input", { type: "checkbox", id: "set-verify", checked: work.verify });
  const ejectBox = h("input", { type: "checkbox", id: "set-eject", checked: work.eject });
  const hour = h("select", { id: "set-hour" }, ...Array.from({ length: 9 }, (_, i) => h("option", { value: i, selected: i === work.day_starts_at_hour }, i === 0 ? "Midnight" : `${i}:00 am`)));
  const col = (stream) => {
    const pr = work[stream];
    const box = h("section", { class: "group" });
    const draw = () => {
      const on = h("input", { type: "checkbox", id: `set-${stream}-on`, checked: pr.enabled });
      on.addEventListener("change", () => { pr.enabled = on.checked; draw(); });
      box.className = `group${pr.enabled ? "" : " off"}`;
      box.replaceChildren(
        h("div", { class: "group-head" }, h("h2", {}, stream === "photos" ? "Photos" : "Videos"), h("label", { class: "switch" }, on)),
        h("div", { class: "row" }, h("span", { class: "lbl" }, "Destination"),
          h("button", { class: `path${pr.dest ? "" : " unset"}`, type: "button", title: pr.dest || "",
            onclick: async () => { await chooseDest(stream, pr); draw(); } },
            h("span", { class: "p" }, pr.dest ? h("bdi", {}, pr.dest) : "Choose a folder…"), h("span", { class: "c" }, "Change"))),
        h("div", { class: "row" }, h("span", { class: "lbl" }, stream === "photos" ? "Camera JPEGs" : "Sony XML sidecars"),
          seg(stream === "photos" ? [[true, "RAW + JPEG"], [false, "RAW only"]] : [[true, "Clips + XML"], [false, "Clips only"]], pr.keep_companions, (v) => { pr.keep_companions = v; draw(); }, "Companions")),
        h("div", { class: "row" }, h("label", { for: `set-${stream}-layout` }, "Folders"), layoutSelect(`set-${stream}-layout`, pr, false, () => {})),
        backupRow(stream, pr, false, draw));
    };
    draw();
    return box;
  };
  form.replaceChildren(
    h("header", {},
      h("h1", {}, firstRun ? "Set up Siftshot" : "Settings"),
      h("p", {}, firstRun
        ? "Siftshot waits in the tray for a Sony card and files every shot by the day it was taken. These defaults are filled in. Change anything you like; you can also adjust them on each import."
        : "Your default preset. Each import starts from these, and you can change them there too.")),
    h("div", { class: "body" },
      h("div", { class: "cols" }, col("photos"), col("videos")),
      h("section", { class: "group" },
        h("h2", {}, "General"),
        h("div", { class: "row" }, h("label", { for: "set-hour" }, "A shooting day starts at"), hour,
          h("span", { class: "hint" }, "Shots before this time go in the previous day's folder, so a late night stays together.")),
        h("label", { class: "check" }, confirm, "Ask before importing"),
        h("label", { class: "check" }, verifyBox, "Verify every copy (re-read and compare checksums)"),
        h("label", { class: "check" }, ejectBox, "Eject the card after a clean import"),
        h("label", { class: "check" }, autostart, navigator.userAgent.includes("Mac") ? "Open at login" : "Start with Windows (in the tray)"),
        h("span", { class: "hint mono" }, S.info.settings_path))),
    h("footer", {},
      firstRun ? null : h("button", { class: "btn", value: "cancel", type: "submit" }, "Cancel"),
      h("button", { class: "btn primary", value: "save", type: "submit" }, firstRun ? "Start using Siftshot" : "Save")));
  dlg.returnValue = "";
  if (firstRun) dlg.addEventListener("cancel", (e) => e.preventDefault(), { once: true });
  dlg.showModal();
  dlg.addEventListener("close", async () => {
    if (dlg.returnValue !== "save") return;
    work.confirm = confirm.checked;
    work.verify = verifyBox.checked;
    work.eject = ejectBox.checked;
    work.day_starts_at_hour = +hour.value;
    try {
      await invoke("save_settings", { settings: work });
      if (autostart.checked !== S.info.autostart) S.info.autostart = await invoke("set_autostart", { on: autostart.checked });
      S.settings = work;
      S.info.first_run = false;
      toast("Settings saved");
      if (S.imp && !S.imp.progress) { S.imp.work = clone(work); if (S.view.kind === "import") loadPreview(false); }
      refreshLibraries();
    } catch (e) { toast(String(e), true); }
  }, { once: true });
}

// ---------- toast ----------
let toastTimer;
function hideToast() { const t = $("#toast"); if (t) t.hidden = true; }
function toast(msg, isErr = false, action = null) {
  const t = $("#toast");
  t.className = `toast${isErr ? " err" : ""}`;
  t.replaceChildren(...[h("span", {}, msg), action && h("button", { class: "btn", type: "button", onclick: () => { action[1](); t.hidden = true; } }, action[0])].filter(Boolean));
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), action ? 9000 : 3500);
}

boot().catch((e) => {
  document.body.append(h("pre", { style: "position:fixed;inset:auto 0 0 0;padding:12px;background:var(--panel);color:var(--danger);white-space:pre-wrap" }, String(e?.stack || e)));
});
