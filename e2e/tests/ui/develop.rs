//! Develop: the GPU preview, sliders, export, crop and straighten, zoom.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, develop_open);
    step!(c, slider_focus_keeps_shortcuts);
    step!(c, develop_export);
    step!(c, crop_and_straighten);
    step!(c, gpu_matches_export);
    step!(c, zoom_and_back);
}

/// D opens the develop panel; exposure re-renders the preview on the GPU (WebGL2).
async fn develop_open(c: &mut Ctx) {
    let s = &c.s;
    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 10, TRUE).await;
    s.js("const r = [...document.querySelectorAll('.develop .slider input')].find(i => i.closest('label').textContent.includes('Exposure')); r.value = '0.7'; r.dispatchEvent(new Event('input', {bubbles: true})); return 1").await;
    s.wait_js(
        "(() => { const v = document.querySelector('#viewer-canvas'); return !!v && !v.classList.contains('under') && v.width > 0; })()",
        20,
        TRUE,
    )
    .await;
    s.shot("07c-develop").await;
}

/// R11: a focused slider keeps its own keys (arrows) and every other shortcut still works (`\` = before,
/// Esc); after a drag too (the slider lets go of focus on pointerup).
async fn slider_focus_keeps_shortcuts(c: &mut Ctx) {
    let s = &c.s;
    let exposure = tag(
        s,
        "[...document.querySelectorAll('.develop .slider input')].find(i => i.closest('label').textContent.includes('Exposure'))",
        "exposure",
    )
    .await;
    let get = format!("return document.querySelector('{exposure}').value");
    let value = || s.js(&get);
    // Keyboard: focus the slider, the arrow nudges it, then `\` shows the photo before its edit.
    let v0 = value().await;
    s.press_on(&exposure, "ArrowRight").await;
    let v1 = value().await;
    assert_ne!(v0, v1, "the focused slider takes the arrow key");
    s.press("\\").await;
    s.wait_js("!!document.querySelector('#viewer-before')", 3, TRUE).await;
    s.press("\\").await;
    s.wait_js("!document.querySelector('#viewer-before')", 3, TRUE).await;
    // Mouse: drag the slider, then `\` again.
    s.drag(&exposure, (0.5, 0.5), (24.0, 0.0)).await;
    s.press("\\").await;
    s.wait_js("!!document.querySelector('#viewer-before')", 3, TRUE).await;
    s.press("\\").await;
    s.wait_js("!document.querySelector('#viewer-before')", 3, TRUE).await;
    // Esc after the drag leaves Edit (Esc order: zoom, then crop or Edit, then the loupe); D brings it back.
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.develop') && !!document.querySelector('#viewer')", 3, TRUE).await;
    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 5, TRUE).await;
}

/// Export writes a JPEG with the camera's metadata.
async fn develop_export(c: &mut Ctx) {
    let s = &c.s;
    s.click(".develop footer .btn.primary").await;
    let exported =
        s.wait_js("document.querySelector('#toast')?.textContent", 60, |v| v.as_str().is_some_and(|s| s.starts_with("Exported"))).await;
    println!("develop: {exported}");
    let ex_dir = s.run().join("Exports");
    let jpgs: Vec<PathBuf> = walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
    assert!(!jpgs.is_empty(), "an export was written under {}", ex_dir.display());
    let meta = s.siftshot_info(&jpgs[0]);
    assert!(meta.contains("taken: Some("), "export carries the shot time: {meta}");
}

/// R opens the crop frame; 1:1, the straighten tool, then R again gives a square, straightened preview.
async fn crop_and_straighten(c: &mut Ctx) {
    let s = &c.s;
    s.press("r").await;
    s.wait_js("!!document.querySelector('.overlay .frame')", 10, TRUE).await;
    let square =
        tag(s, "[...document.querySelectorAll('.develop .aspects button')].find(b => b.textContent === '1:1')", "aspect-1-1").await;
    s.click(&square).await;
    s.wait_js("(() => { const r = document.querySelector('.overlay .frame').getBoundingClientRect(); return Math.abs(r.width - r.height) < 2; })()", 5, TRUE).await;
    s.shot("07d-crop").await;
    // Straighten tool: Ctrl+drag along a line 3° downhill to the right → Angle −3.0°. (Synthetic pointer
    // events: Ctrl+drag is a right-button drag on macOS, so the real gesture differs per platform.)
    s.js("const o = document.querySelector('.overlay'), r = o.getBoundingClientRect(); const x0 = r.left + 40, y0 = r.top + r.height / 2, x1 = x0 + 300, y1 = y0 + 300 * Math.tan(3 * Math.PI / 180); const ev = (t, x, y) => o.dispatchEvent(new PointerEvent(t, {clientX: x, clientY: y, ctrlKey: true, bubbles: true, pointerId: 1})); ev('pointerdown', x0, y0); ev('pointermove', x1, y1); ev('pointerup', x1, y1); return 1").await;
    let ang = s
        .wait_js(
            "[...document.querySelectorAll('.develop .slider')].find(l => l.textContent.includes('Angle')).querySelector('output').textContent",
            5,
            |v| v.as_str() == Some("-3.0°"),
        )
        .await;
    println!("straighten tool: {ang}");
    s.press("r").await;
    let square = s.wait_js("(() => { const i = document.querySelector('#viewer-canvas'); return !document.querySelector('.overlay') && i.width > 0 ? Math.abs(i.width - i.height) : -1; })()", 20, |v| v.as_i64().is_some_and(|d| (0..=2).contains(&d))).await;
    println!("crop square diff: {square}");
}

/// The GPU preview matches the Rust renderer that exports use (straighten + crop + exposure); E closes develop.
async fn gpu_matches_export(c: &mut Ctx) {
    let s = &c.s;
    // The straightened, square edit is saved (the parity check reads it back).
    s.wait_js("(async () => { const path = document.querySelector('#viewer-canvas').dataset.path; const e = await window.__TAURI__.core.invoke('get_edit', {path}); return e.angle < -2.9; })()", 10, TRUE).await;
    s.js("window.__parity = null; (async () => { const cv = document.querySelector('#viewer-canvas'), path = cv.dataset.path; const edit = await window.__TAURI__.core.invoke('get_edit', {path}); const url = await window.__TAURI__.core.invoke('develop_preview', {path, edit, max: 2400}); const im = new Image(); im.src = url; await im.decode(); const W = 96, H = Math.round(W * cv.height / cv.width); const shrink = (src, w, h) => { let cur = src, cw = src.width || src.naturalWidth, ch = src.height || src.naturalHeight; do { cw = Math.max(w, Math.round(cw / 2)); ch = Math.max(h, Math.round(ch / 2)); const k = document.createElement('canvas'); k.width = cw; k.height = ch; const g = k.getContext('2d'); g.imageSmoothingQuality = 'high'; g.drawImage(cur, 0, 0, cw, ch); cur = k; } while (cw > w || ch > h); return cur.getContext('2d').getImageData(0, 0, w, h).data; }; const px = (src) => shrink(src, W, H); const a = px(cv), b = px(im); let d = 0; const sg = [0, 0, 0]; for (let i = 0; i < a.length; i += 4) { for (let k = 0; k < 3; k++) { d += Math.abs(a[i+k] - b[i+k]); sg[k] += (a[i+k] - b[i+k]) / (W * H); } } window.__gpuUrl = cv.toDataURL('image/png'); window.__rustUrl = url; window.__parity = {diff: d / (W * H * 3), signed: sg.map(v => +v.toFixed(2)), angle: edit.angle, exposure: edit.exposure, gpu: [cv.width, cv.height], rust: [im.naturalWidth, im.naturalHeight]}; })().catch(e => window.__parity = {error: String(e)}); return 1").await;
    let parity = s.wait_js("window.__parity", 30, |v| !v.is_null()).await;
    println!("gpu vs rust: {parity}");
    if std::env::var("SIFTSHOT_E2E_DUMP").is_ok() {
        use base64::Engine as _;
        for (k, f) in [("__gpuUrl", "gpu.png"), ("__rustUrl", "rust.jpg")] {
            let u = s.js(&format!("return window.{k}")).await;
            let b64 = u.as_str().unwrap().split(',').nth(1).unwrap();
            std::fs::write(s.run().join(f), base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
        }
    }
    // The Linux route renders WebGL in software (Mesa llvmpipe under Xvfb), about one level darker.
    let bias = if s.route.platform == siftshot_e2e::Platform::Linux { 1.5 } else { 1.0 };
    assert!(
        parity["diff"].as_f64().is_some_and(|d| d < 2.0)
            && parity["signed"].as_array().is_some_and(|v| v.iter().all(|x| x.as_f64().unwrap_or(9.0).abs() < bias))
            && parity["angle"].as_f64().is_some_and(|a| a < -2.9),
        "GPU preview matches the export renderer: {parity}"
    );
    s.press("e").await; // E: the plain loupe (D never toggles, D4)
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
}

/// A click zooms to 100% on the in-camera preview; Esc back to fit, Esc again to the grid (focus returns).
async fn zoom_and_back(c: &mut Ctx) {
    let s = &c.s;
    s.click("#viewer-img").await;
    // Full resolution: larger than the 2560 px picture the viewer fits to the screen.
    s.wait_js("document.querySelector('.viewer-stage.zoomed:not(.loading) img')?.naturalWidth", 30, |v| v.as_u64().unwrap_or(0) > 2560)
        .await;
    s.shot("07b-viewer-100").await;
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#viewer') && !document.querySelector('.viewer-stage').classList.contains('zoomed')", 5, TRUE)
        .await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let refocus = s.js("return [...document.querySelectorAll('.tile')].indexOf(document.activeElement)").await;
    assert_eq!(refocus, json!(2), "closing the viewer returns focus to the shot");
}
