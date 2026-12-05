//! The histogram (Lightroom's place: the top of the right panel, in Edit and the loupe): what it counts
//! follows the edit, the clip warnings and J's overlay, dragging a tonal zone, and how smooth the frames
//! stay meanwhile.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, histogram_in_edit);
    step!(c, histogram_follows_the_edit);
    step!(c, histogram_zone_drag);
    step!(c, histogram_in_the_loupe);
}

/// The photo this area uses, in Edit by a deep link (tile 2 of the last day, as Develop's), unedited:
/// earlier areas leave it edited (brighter), so the panel's Reset runs first. (Not the photo menu's
/// Reset edit: after a right-click menu WebKitGTK still counts the secondary button as held, and the
/// next press on the plot fires no `pointerdown`; see find.rs.)
async fn edit(s: &Session) -> Value {
    open_last_day(s).await;
    s.wait_js(ANALYSED, 30, TRUE).await;
    let p = open_tile(s, 2, "edit").await;
    s.wait_js("document.querySelector('#viewer-canvas')?.dataset.path ?? null", 10, |v| v.is_string()).await;
    s.click("#develop-reset").await;
    s.wait_js("+document.querySelector('#slider-exposure').value", 10, |v| v.as_f64() == Some(0.0)).await;
    json!(p)
}

/// The histogram's luma mean once it has counted (0..1).
async fn mean(s: &Session) -> f64 {
    let v = s.wait_js("document.querySelector('#histogram')?.dataset.mean ?? null", 15, |v| v.is_string()).await;
    v.as_str().unwrap().parse().unwrap()
}

/// Frame times from now until `frames_end` (rAF stamps): the page's smoothness while something moves.
async fn frames_start(s: &Session) {
    s.js("window.__fr = []; window.__frOn = true; const f = (t) => { __fr.push(t); if (__frOn) requestAnimationFrame(f); }; requestAnimationFrame(f); return 1").await;
}
async fn frames_end(s: &Session, what: &str) -> Value {
    let v = s
        .js("__frOn = false; const d = __fr.slice(1).map((t, i) => t - __fr[i]).sort((a, b) => a - b); \
             return { frames: __fr.length, p50: d[Math.floor(d.length * 0.5)] ?? 0, p95: d[Math.floor(d.length * 0.95)] ?? 0, max: d[d.length - 1] ?? 0 }")
        .await;
    println!("  {what}: frames {v}");
    v
}

/// Set a Light slider as a drag ends (input, then change: one saved step).
async fn set_slider(s: &Session, id: &str, v: f64) {
    s.js(&format!(
        "const r = document.querySelector('#slider-{id}'); r.value = '{v}'; r.dispatchEvent(new Event('input', {{bubbles: true}})); r.dispatchEvent(new Event('change', {{bubbles: true}})); return 1"
    ))
    .await;
}

/// Edit opens with the histogram window: it counts the photo as drawn and says its settings under it.
async fn histogram_in_edit(c: &mut Ctx) {
    let s = &c.s;
    edit(s).await;
    s.wait_js("!!document.querySelector('#histogram')", 10, TRUE).await;
    let m = mean(s).await;
    assert!(m > 0.02 && m < 0.98, "a photo's histogram, not an empty or blank one: mean {m}");
    // The plot has been drawn (pixels in the canvas).
    let drawn = s.js("const c = document.querySelector('#histogram canvas'); const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let n = 0; for (let i = 3; i < d.length; i += 4) if (d[i]) n++; return n / (d.length / 4)").await;
    println!("  plot covered: {drawn}, mean {m}");
    assert!(drawn.as_f64().unwrap() > 0.05, "the plot is drawn: {drawn}");
    // In the Edit panel, first, never over the photo.
    let place = s.js("const h = document.querySelector('#histogram'), p = document.querySelector('.develop'), st = document.querySelector('.viewer-stage').getBoundingClientRect(); return { inPanel: !!h.closest('.develop'), first: p.querySelector('section, .top') === h.closest('.top'), left: h.getBoundingClientRect().left, stageRight: st.right, stageHeight: st.height }").await;
    println!("  placed: {place}");
    assert_eq!(place["inPanel"], json!(true), "the histogram is in the Edit panel: {place}");
    assert_eq!(place["first"], json!(true), "first in the panel: {place}");
    assert!(place["left"].as_f64().unwrap() >= place["stageRight"].as_f64().unwrap() - 0.5, "beside the photo, not over it: {place}");
    assert!(place["stageHeight"].as_f64().unwrap() > 200.0, "the photo keeps its height: {place}");
    s.shot("hist-01-edit").await;
}

/// Exposure up: the histogram moves right while the slider moves (frames measured), the highlight
/// warning lights, J shows the clipped pixels on the photo; back down: they go.
async fn histogram_follows_the_edit(c: &mut Ctx) {
    let s = &c.s;
    edit(s).await;
    set_slider(s, "exposure", 0.0).await;
    let m0 = mean(s).await;
    // A real slider drag, frames measured while the GPU and the histogram follow it.
    // The same slider drag without the histogram, then with it: what counting costs a frame.
    let exposure = tag(s, "document.querySelector('#slider-exposure')", "hist-exposure").await;
    s.press("Mod+0").await;
    s.wait_js("!document.querySelector('#histogram')", 5, TRUE).await;
    frames_start(s).await;
    s.drag_paced(&exposure, (0.5, 0.5), (120.0, 0.0), Duration::from_millis(60)).await;
    let without = frames_end(s, "slider drag, no histogram").await;
    set_slider(s, "exposure", 0.0).await;
    s.press("Mod+0").await;
    mean(s).await;
    frames_start(s).await;
    s.drag_paced(&exposure, (0.5, 0.5), (120.0, 0.0), Duration::from_millis(60)).await;
    let with = frames_end(s, "slider drag, histogram shown").await;
    let p50 = |v: &Value| v["p50"].as_f64().unwrap();
    assert!(p50(&with) <= p50(&without) * 1.25 + 8.0, "the histogram costs little a frame: {without} → {with}");
    set_slider(s, "exposure", 2.5).await;
    let m1 =
        s.wait_js("+(document.querySelector('#histogram')?.dataset.mean ?? 0)", 10, |v| v.as_f64().is_some_and(|m| m > m0 + 0.08)).await;
    println!("  mean {m0} → {m1} at +2.5 EV");
    let lit = s
        .wait_js("document.querySelector('#histogram-clip-highlights')?.dataset.clip ?? ''", 10, |v| {
            v.as_str().is_some_and(|t| !t.is_empty())
        })
        .await;
    println!("  highlights clipped in: {lit}");
    s.shot("hist-02-overexposed").await;
    s.press("j").await;
    let red = s
        .wait_js(
            "(() => { const c = document.querySelector('#viewer-clip'); if (!c || !c.width) return 0; const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let n = 0; for (let i = 0; i < d.length; i += 4) if (d[i + 3] && d[i] === 255) n++; return n / (d.length / 4); })()",
            10,
            |v| v.as_f64().is_some_and(|f| f > 0.001),
        )
        .await;
    println!("  overlay red share: {red}");
    s.shot("hist-03-clipping-overlay").await;
    s.press("j").await;
    s.wait_js("!document.querySelector('#viewer-clip')", 5, TRUE).await;
    set_slider(s, "exposure", 0.0).await;
    s.wait_js("+(document.querySelector('#histogram')?.dataset.mean ?? 0)", 10, |v| v.as_f64().is_some_and(|m| (m - m0).abs() < 0.03))
        .await;
}

/// A sideways drag in the middle zone moves Exposure (the whole plot = the slider's range), one undo step.
async fn histogram_zone_drag(c: &mut Ctx) {
    let s = &c.s;
    let path = edit(s).await;
    set_slider(s, "exposure", 0.0).await;
    mean(s).await;
    s.hover("#histogram canvas", (0.5, 0.5)).await;
    let words = s
        .wait_js("document.querySelector('#histogram-readout')?.textContent ?? ''", 5, |v| {
            v.as_str().is_some_and(|t| t.contains("Exposure"))
        })
        .await;
    println!("  hover: {words}");
    s.drag_paced("#histogram canvas", (0.5, 0.5), (32.0, 0.0), Duration::from_millis(30)).await;
    let get = format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).exposure)()");
    let e = s.wait_js(&get, 10, |v| v.as_f64().is_some_and(|e| e > 0.5)).await;
    println!("  exposure after a 32 px zone drag: {e}");
    s.press("Mod+z").await;
    s.wait_js(&get, 10, |v| v.as_f64().is_some_and(|e| e.abs() < 1e-6)).await;
}

/// The loupe: none by default; Ctrl/⌘+0 shows it in a right panel of its own (beside the photo), again hides it.
async fn histogram_in_the_loupe(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
    s.wait_js(ANALYSED, 30, TRUE).await;
    open_tile(s, 2, "loupe").await;
    s.wait_js("!!document.querySelector('#viewer') && !document.querySelector('.develop')", 10, TRUE).await;
    s.wait_js("!document.querySelector('#histogram')", 5, TRUE).await;
    s.press("Mod+0").await;
    let m = mean(s).await;
    let side = s.js("const h = document.querySelector('#histogram'); return !!h.closest('#histogram-panel') && h.getBoundingClientRect().left >= document.querySelector('.viewer-stage').getBoundingClientRect().right - 0.5").await;
    println!("  loupe mean {m}, in its panel beside the photo: {side}");
    assert_eq!(side, json!(true));
    s.shot("hist-05-loupe").await;
    s.press("Mod+0").await;
    s.wait_js("!document.querySelector('#histogram')", 5, TRUE).await;
}
