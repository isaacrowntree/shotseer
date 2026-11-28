//! Develop: the GPU preview, sliders, export, crop and straighten, zoom.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, develop_open);
    step!(c, slider_focus_keeps_shortcuts);
    step!(c, drag_is_one_undo_step);
    step!(c, develop_export);
    step!(c, crop_and_straighten);
    step!(c, crop_esc_cancels_enter_keeps);
    step!(c, gpu_matches_export);
    step!(c, export_sheet_sizes);
    step!(c, text_watermark_in_its_corner);
    step!(c, edited_thumbnail_in_the_grid);
    step!(c, zoom_and_back);
    step!(c, paste_to_selection);
}

/// D opens the develop panel; exposure re-renders the preview on the GPU (WebGL2).
async fn develop_open(c: &mut Ctx) {
    let s = &c.s;
    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 10, TRUE).await;
    s.js("const r = document.querySelector('#slider-exposure'); r.value = '0.7'; r.dispatchEvent(new Event('input', {bubbles: true})); return 1").await;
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
    let exposure = tag(s, "document.querySelector('#slider-exposure')", "exposure").await;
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

/// The photo the Edit panel is on (its `view`, as the app passes it to commands).
async fn dev_path(s: &Session) -> Value {
    s.wait_js("document.querySelector('#viewer-canvas')?.dataset.path ?? null", 10, |v| v.is_string()).await
}

/// The saved edit of `path` (`get_edit`).
async fn saved_edit(s: &Session, path: &Value) -> Value {
    s.js(&format!("return await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})")).await
}

/// Stream D: a slow drag (the hand stops longer than the save debounce between moves) is still one
/// undo step; Ctrl/⌘+Z goes back to where the drag began, redo to where it ended.
async fn drag_is_one_undo_step(c: &mut Ctx) {
    let s = &c.s;
    let path = dev_path(s).await;
    let exposure = tag(s, "document.querySelector('#slider-exposure')", "exposure-undo").await;
    let start = saved_edit(s, &path).await["exposure"].as_f64().unwrap();
    s.drag_paced(&exposure, (0.5, 0.5), (64.0, 0.0), Duration::from_millis(600)).await;
    let end = s
        .wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).exposure)()"), 10, |v| {
            v.as_f64().is_some_and(|e| (e - start).abs() > 0.2)
        })
        .await
        .as_f64()
        .unwrap();
    println!("  drag: exposure {start} → {end}");
    s.press("Mod+z").await;
    let back = s
        .wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).exposure)()"), 10, |v| {
            v.as_f64().is_some_and(|e| (e - end).abs() > 1e-6)
        })
        .await;
    assert!((back.as_f64().unwrap() - start).abs() < 1e-6, "one undo takes the whole drag back: {start} → {end}, undo gave {back}");
    let shown = s.js("return +document.querySelector('#slider-exposure').value").await;
    assert!((shown.as_f64().unwrap() - start).abs() < 1e-6, "the slider shows it too: {shown}");
    s.press("Mod+Shift+z").await;
    s.wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).exposure)()"), 10, |v| {
        v.as_f64().is_some_and(|e| (e - end).abs() < 1e-6)
    })
    .await;
    let toast = s.js("return document.querySelector('#toast')?.textContent ?? ''").await;
    println!("  redo toast: {toast}");
    assert!(toast.as_str().is_some_and(|t| t.contains("Exposure")), "undo names the change: {toast}");
}

/// Export from the Edit panel opens the Export sheet; Full size writes a JPEG with the camera's metadata.
async fn develop_export(c: &mut Ctx) {
    let s = &c.s;
    s.click("#develop-export").await;
    s.wait_js("!!document.querySelector('dialog#export[open]')", 10, TRUE).await;
    s.shot("07e-export-sheet").await;
    s.click("#export-preset-full").await;
    s.click("#export-go").await;
    let r = s.wait_js("document.querySelector('#export-result')?.textContent ?? null", 60, |v| v.is_string()).await;
    println!("develop: {r}");
    assert!(r.as_str().unwrap().contains("1 photo exported"), "{r}");
    let ex_dir = s.run().join("Exports");
    let jpgs: Vec<PathBuf> = walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
    assert!(!jpgs.is_empty(), "an export was written under {}", ex_dir.display());
    let meta = s.siftshot_info(&jpgs[0]);
    assert!(meta.contains("taken: Some("), "export carries the shot time: {meta}");
    s.click("#export-close").await;
    s.wait_js("!document.querySelector('dialog#export')", 5, TRUE).await;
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
    let ang = s.wait_js("document.querySelector('[data-slider=angle] .value').value", 5, |v| v.as_str() == Some("-3.0")).await;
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
    // ...and the preview shows it: the step before ends once the undo of its 9:16 crop is stored,
    // and the loupe draws the square crop again only after that save returns (a frame later).
    s.wait_js(
        "(() => { const i = document.querySelector('#viewer-canvas'); return i.width > 0 && Math.abs(i.width - i.height) <= 2; })()",
        10,
        TRUE,
    )
    .await;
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

/// J5-12: Esc cancels a crop (back to the frame from before crop mode), Enter keeps it; X turns the
/// frame between landscape and portrait; the whole crop is one undo step.
async fn crop_esc_cancels_enter_keeps(c: &mut Ctx) {
    let s = &c.s;
    let path = dev_path(s).await;
    // The square crop from the step before (saved a moment after R).
    let before = s
        .wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).crop)()"), 10, |v| !v.is_null())
        .await;
    s.press("r").await;
    s.wait_js("!!document.querySelector('.overlay .frame')", 10, TRUE).await;
    s.click(".develop .aspects button[data-ratio='1.7778']").await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.overlay') && !!document.querySelector('.develop')", 5, TRUE).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(saved_edit(s, &path).await["crop"], before, "Esc left the crop as it was");
    // Again, turned to portrait with X, kept with Enter.
    s.press("r").await;
    s.wait_js("!!document.querySelector('.overlay .frame')", 10, TRUE).await;
    s.click(".develop .aspects button[data-ratio='1.7778']").await;
    s.press("x").await;
    s.wait_js(
        "(() => { const r = document.querySelector('.overlay .frame').getBoundingClientRect(); return r.height > r.width * 1.5; })()",
        5,
        TRUE,
    )
    .await;
    s.press("Enter").await;
    s.wait_js("!document.querySelector('.overlay')", 5, TRUE).await;
    let kept = s
        .wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).crop)()"), 10, |v| v != &before)
        .await;
    let c = kept.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(c[3] * 2000.0 > c[2] * 3000.0 * 1.5, "Enter kept a portrait 9:16 crop: {kept}");
    // One undo: the square crop from before.
    s.press("Mod+z").await;
    s.wait_js(
        &format!("(async () => JSON.stringify((await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).crop))()"),
        10,
        |v| v.as_str() == Some(&before.to_string()),
    )
    .await;
}

/// J5-01: every export preset gives the right pixel size for a cropped and straightened photo: the
/// size applies to the crop (a square, −3°, of a 3000 × 2000 photo), never to the photo before it.
async fn export_sheet_sizes(c: &mut Ctx) {
    let s = &c.s;
    s.press("d").await;
    let path = dev_path(s).await;
    let edit = saved_edit(s, &path).await;
    assert!(edit["angle"].as_f64().unwrap() < -2.9, "the photo is straightened: {edit}");
    let crop: Vec<f64> = edit["crop"].as_array().expect("the photo is cropped").iter().map(|v| v.as_f64().unwrap()).collect();
    let local = s.route.local(path.as_str().unwrap());
    let (w0, h0) = siftshot::preview::jpeg_size(&std::fs::read(&local).unwrap_or_else(|e| panic!("{}: {e}", local.display()))).unwrap();
    let (cw, ch) = ((w0 as f64 * crop[2]).round(), (h0 as f64 * crop[3]).round());
    println!("  photo {w0}×{h0}, crop {cw}×{ch}");
    s.click("#develop-export").await;
    s.wait_js("!!document.querySelector('dialog#export[open]')", 10, TRUE).await;
    s.click("#export-what-current").await;
    let ex_dir = s.run().join("Exports");
    let jpgs = || walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect::<Vec<_>>();
    for (id, fit) in [
        ("sharing", (2048.0, 2048.0)),
        ("instagram", (1080.0, 1350.0)),
        ("web", (2560.0, 2560.0)),
        ("full", (f64::MAX, f64::MAX)),
        ("print", (f64::MAX, f64::MAX)),
    ] {
        let k = (fit.0 / cw).min(fit.1 / ch).min(1.0);
        let want = ((cw * k).round() as i64, (ch * k).round() as i64);
        let had = jpgs();
        s.click(&format!("#export-preset-{id}")).await;
        // The sheet says the size before exporting (±1 px: it measures the photo, not the render).
        let line = s
            .wait_js(
                &format!(
                    "(() => {{ const m = /^(\\d+) × (\\d+) px/.exec(document.querySelector('#export-size-line')?.textContent ?? ''); return !!m && Math.abs(+m[1] - {}) <= 1 && Math.abs(+m[2] - {}) <= 1 ? m[0] : null; }})()",
                    want.0, want.1
                ),
                10,
                |v| v.is_string(),
            )
            .await;
        s.click("#export-go").await;
        s.wait_js("(() => { const r = document.querySelector('#export-result'); return !!r && !document.querySelector('#export-progress') && r.textContent.includes('exported'); })()", 60, TRUE).await;
        let new = jpgs().into_iter().find(|p| !had.contains(p)).unwrap_or_else(|| panic!("{id}: a new file"));
        let got = siftshot::preview::jpeg_size(&std::fs::read(&new).unwrap()).unwrap();
        println!("  {id}: {got:?} (want {want:?}; sheet said {line})");
        assert!((got.0 as i64 - want.0).abs() <= 1 && (got.1 as i64 - want.1).abs() <= 1, "{id}: {got:?}, want {want:?}");
    }
    s.shot("07f-export-done").await;
    s.click("#export-close").await;
    s.wait_js("!document.querySelector('dialog#export')", 5, TRUE).await;
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
}

/// Stream D2: a text watermark lands in its corner of the exported file. The same photo is exported
/// with the text (bottom right, the default corner) and then without it (which also leaves the sheet's
/// remembered choice off for later steps); every pixel that differs sits in the bottom-right corner.
async fn text_watermark_in_its_corner(c: &mut Ctx) {
    let s = &c.s;
    s.press("d").await;
    s.wait_js("!document.querySelector('.develop').inert", 10, TRUE).await;
    s.click("#develop-export").await;
    s.wait_js("!!document.querySelector('dialog#export[open]')", 10, TRUE).await;
    s.click("#export-what-current").await;
    s.click("#export-preset-sharing").await;
    let ex_dir = s.run().join("Exports");
    let jpgs = || walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect::<Vec<_>>();
    let export = || async {
        let had = jpgs();
        s.click("#export-go").await;
        s.wait_js("(() => { const r = document.querySelector('#export-result'); return !!r && !document.querySelector('#export-progress') && r.textContent.includes('exported'); })()", 60, TRUE).await;
        jpgs().into_iter().find(|p| !had.contains(p)).expect("a new export")
    };
    if !s.js("return document.querySelector('#export-mark').checked").await.as_bool().unwrap_or(false) {
        s.click("#export-mark").await;
    }
    s.click("#export-mark-text-kind").await;
    s.click("#export-mark-text").await;
    for ch in "siftshot2026".chars() {
        s.press(&ch.to_string()).await;
    }
    s.wait_js("document.querySelector('#export-mark-text').value", 5, |v| v == &json!("siftshot2026")).await;
    s.shot("07g-text-watermark").await;
    let marked = export().await;
    s.click("#export-mark").await;
    s.wait_js("!document.querySelector('#export-mark').checked", 5, TRUE).await;
    let plain = export().await;
    let (a, b) = (siftshot::preview::decode(&marked, 8192).unwrap(), siftshot::preview::decode(&plain, 8192).unwrap());
    assert_eq!(a.dimensions(), b.dimensions());
    let (w, h) = a.dimensions();
    let (mut x0, mut y0, mut n) = (w, h, 0u32);
    for (x, y, p) in a.enumerate_pixels() {
        let q = b.get_pixel(x, y);
        if (0..3).any(|k| (p[k] as i32 - q[k] as i32).abs() > 40) {
            (x0, y0, n) = (x0.min(x), y0.min(y), n + 1);
        }
    }
    println!("  watermark: {n} pixels changed, from ({x0}, {y0}) in {w}×{h}");
    assert!(n > 200, "the text was drawn: {n} pixels");
    assert!(x0 > w * 3 / 5 && y0 > h * 3 / 4, "only the bottom-right corner changed: from ({x0}, {y0}) in {w}×{h}");
    s.click("#export-close").await;
    s.wait_js("!document.querySelector('dialog#export')", 5, TRUE).await;
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
}

/// Stream D2 (PIPE): the grid shows the edit. The straightened square crop made above is what its tile
/// shows (square, its edited picture swapped in after the camera's), unlike the camera's own picture
/// (3:2) and unlike an unedited neighbour, which stays as shot.
async fn edited_thumbnail_in_the_grid(c: &mut Ctx) {
    let s = &c.s;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let r = s
        .wait_js(
            "(() => { const t = [...document.querySelectorAll('#main .tile img')], i = t[2]; \
             const o = t.find((x, k) => k !== 2 && x.dataset.edited === undefined && x.complete && x.naturalWidth && !x.src.includes('&e=')); \
             return i && o && i.dataset.edited !== undefined && i.complete && i.naturalWidth ? {w: i.naturalWidth, h: i.naturalHeight, src: i.src, other: o.dataset.edited !== undefined, plain: o.naturalWidth / o.naturalHeight} : null; })()",
            30,
            |v| v.is_object(),
        )
        .await;
    println!("  edited tile: {r}");
    let (w, h) = (r["w"].as_f64().unwrap(), r["h"].as_f64().unwrap());
    assert!((w / h - 1.0).abs() < 0.02, "the tile shows the square crop: {w}×{h}");
    assert!(r["src"].as_str().unwrap().contains("&e="), "drawn with its edit: {r}");
    assert!(!r["other"].as_bool().unwrap() && (r["plain"].as_f64().unwrap() - 1.5).abs() < 0.05, "an unedited tile stays as shot: {r}");
    // The camera's picture of the same photo is 3:2: the edited tile isn't it.
    let plain = s
        .js("return await new Promise((ok) => { const t = document.querySelectorAll('#main .tile')[2]; const im = new Image(); im.onload = () => ok(im.naturalWidth / im.naturalHeight); im.onerror = () => ok(0); im.src = t.querySelector('img').src.replace(/&p=edit|&e=[0-9a-f]+/g, ''); })")
        .await;
    assert!((plain.as_f64().unwrap() - 1.5).abs() < 0.05, "the original is 3:2: {plain}");
    s.shot("07h-edited-tile").await;
    // Back in the loupe on that photo, as the next step expects.
    let tile = tag(s, "document.querySelectorAll('#main .tile')[2]", "edited-tile").await;
    s.double_click(&tile).await;
    s.wait_js("!!document.querySelector('#viewer')", 5, TRUE).await;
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

/// J5-10: Copy settings (choosing tools) from one photo, Paste to every selected photo: light,
/// colour, lens and straighten go, the crop stays each photo's own; one undo takes the paste back.
async fn paste_to_selection(c: &mut Ctx) {
    let s = &c.s;
    let src = tag(s, "document.querySelectorAll('#main .tile')[2]", "paste-src").await;
    let far = tag(s, "document.querySelectorAll('#main .tile')[4]", "paste-far").await;
    let keys = s.js("return [...document.querySelectorAll('#main .tile')].slice(2, 5).map(t => t.dataset.key)").await;
    let others: Vec<Value> = keys.as_array().unwrap()[1..].to_vec();
    s.click(&far).await;
    s.click_with("Shift", &src).await;
    s.wait_js("document.querySelectorAll('#main .tile.selected').length", 5, |v| v.as_u64() == Some(3)).await;
    s.press("d").await;
    let path = dev_path(s).await;
    let from = saved_edit(s, &path).await;
    assert!(from["angle"].as_f64().unwrap() < -2.9 && !from["crop"].is_null(), "the source photo is the straightened, cropped one: {from}");
    s.wait_js("!document.querySelector('.develop').inert", 10, TRUE).await;
    s.click("#develop-copy").await;
    s.wait_js("!!document.querySelector('#develop-copy-box')", 5, TRUE).await;
    let ticked =
        s.js("return [...document.querySelectorAll('#develop-copy-box input')].filter(i => i.checked).map(i => i.dataset.tool)").await;
    assert_eq!(ticked, json!(["light", "colour", "lens", "straighten"]), "crop and dust start unticked");
    s.click("#develop-copy-go").await;
    let label = s
        .wait_js("document.querySelector('#develop-paste')?.textContent ?? ''", 5, |v| v.as_str().is_some_and(|t| t.contains("Paste to 3")))
        .await;
    println!("  {label}");
    s.click("#develop-paste").await;
    for k in &others {
        let e = s
            .wait_js(&format!("(async () => await window.__TAURI__.core.invoke('get_edit', {{path: {k}}}))()"), 10, |v| {
                v["angle"].as_f64().is_some_and(|a| (a - from["angle"].as_f64().unwrap()).abs() < 1e-3)
            })
            .await;
        assert!(e["crop"].is_null(), "the crop isn't pasted: {e}");
        assert!((e["exposure"].as_f64().unwrap() - from["exposure"].as_f64().unwrap()).abs() < 1e-6, "light is pasted: {e}");
    }
    s.press("Mod+z").await;
    for k in &others {
        s.wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {k}}})).angle)()"), 10, |v| {
            v.as_f64() == Some(0.0)
        })
        .await;
    }
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    // Back to one selected photo, as the next areas expect.
    s.click(&src).await;
    s.wait_js("document.querySelectorAll('#main .tile.selected').length", 5, |v| v.as_u64() == Some(1)).await;
}
