//! Develop: the GPU preview, sliders, export, crop and straighten, zoom.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, develop_open);
    step!(c, slider_focus_keeps_shortcuts);
    step!(c, drag_is_one_undo_step);
    step!(c, vignette_darkens_the_corners);
    step!(c, look_click_applies_it);
    step!(c, develop_export);
    step!(c, crop_and_straighten);
    step!(c, crop_esc_cancels_enter_keeps);
    step!(c, crop_pinch_zoom);
    step!(c, crop_corner_turns_portrait);
    step!(c, rotate_quarter_turns);
    step!(c, gpu_matches_export);
    step!(c, export_sheet_sizes);
    step!(c, text_watermark_in_its_corner);
    step!(c, saved_watermarks_from_settings);
    step!(c, edited_thumbnail_in_the_grid);
    step!(c, zoom_and_back);
    step!(c, zoom_shows_the_edit_as_rendered); // stream DESKUI
    step!(c, paste_to_selection);
    step!(c, spot_tool_places_a_spot);
    step!(c, spot_tool_moves_resizes_and_removes);
    step!(c, hand_spots_gpu_matches_rust);
    step!(c, exports_folder_from_settings);
    step!(c, save_frame_beside_the_clip);
}

/// D opens the develop panel; exposure re-renders the preview on the GPU (WebGL2).
async fn develop_open(c: &mut Ctx) {
    let s = &c.s;
    loupe_photo(s, 2).await;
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

/// The Vignette section: Amount darkens the preview's corners and leaves its middle, it's saved
/// with the edit, and double-click puts it back to none.
async fn vignette_darkens_the_corners(c: &mut Ctx) {
    let s = &c.s;
    let path = edit_photo(s, 2).await;
    // The preview shrunk to 64 px wide: the mean of its top-left and middle 8×8 blocks.
    const PROBE: &str = "return (() => { const cv = document.querySelector('#viewer-canvas'); if (!cv || !cv.width) return null; const W = 64, H = Math.round(64 * cv.height / cv.width); const k = document.createElement('canvas'); k.width = W; k.height = H; const g = k.getContext('2d'); g.drawImage(cv, 0, 0, W, H); const d = g.getImageData(0, 0, W, H).data; const mean = (x0, y0) => { let t = 0; for (let y = y0; y < y0 + 8; y++) for (let x = x0; x < x0 + 8; x++) { const i = (y * W + x) * 4; t += d[i] + d[i+1] + d[i+2]; } return t / 192; }; return [mean(0, 0), mean(W / 2 - 4, Math.round(H / 2) - 4)]; })()";
    let probe = || async {
        let v = s.wait_js(&PROBE["return ".len()..], 20, Value::is_array).await;
        (v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
    };
    s.wait_js("document.querySelector('#slider-vignette')?.value", 10, |v| v == &json!("0")).await;
    let (corner0, mid0) = probe().await;
    s.js("const r = document.querySelector('#slider-vignette'); r.value = '-80'; r.dispatchEvent(new Event('input', {bubbles: true})); r.dispatchEvent(new Event('change', {bubbles: true})); return 1").await;
    s.wait_js("document.querySelector('[data-slider=vignette] .value').value", 5, |v| v == &json!("-80")).await;
    let mut got = (corner0, mid0);
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        got = probe().await;
        if got.0 < corner0 * 0.75 {
            break;
        }
    }
    println!("  vignette: corner {corner0:.1} → {:.1}, middle {mid0:.1} → {:.1}", got.0, got.1);
    assert!(got.0 < corner0 * 0.75, "the corner is darker: {corner0:.1} → {:.1}", got.0);
    assert!((got.1 - mid0).abs() < 3.0, "the middle is untouched: {mid0:.1} → {:.1}", got.1);
    s.shot("07d-vignette").await;
    let vignette = |e: Value| e["vignette"].as_f64().unwrap_or(0.0);
    for _ in 0..40 {
        if vignette(saved_edit(s, &path).await) == -80.0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(vignette(saved_edit(s, &path).await), -80.0, "saved with the edit");
    // The section is below the panel's fold.
    s.js("document.querySelector('#slider-vignette').scrollIntoView({block: 'center'}); return 1").await;
    s.double_click("#slider-vignette").await;
    s.wait_js("document.querySelector('[data-slider=vignette] .value').value", 5, |v| v == &json!("0")).await;
    for _ in 0..40 {
        if vignette(saved_edit(s, &path).await) == 0.0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(vignette(saved_edit(s, &path).await), 0.0, "double-click puts it back to none");
}

/// Edit's Looks, as Lightroom Classic's Presets: a list, nothing shows a look until it's clicked (hovering
/// one leaves the photo's edit as it is); a click makes it in full and applies it, one undo step.
async fn look_click_applies_it(c: &mut Ctx) {
    let s = &c.s;
    let path = edit_photo(s, 2).await;
    s.wait_js("!!document.querySelector('[data-look=club] .pick')", 20, TRUE).await;
    assert!(s.js("return document.querySelectorAll('#develop-looks img').length").await == json!(0), "no styled thumbnails");
    let halation = |e: Value| e["halation"].as_f64().unwrap_or(0.0);
    let before = halation(saved_edit(s, &path).await);
    s.js("document.querySelector('[data-look=club] .pick').scrollIntoView({block: 'center'}); return 1").await;
    s.click("[data-look=club] .pick").await;
    let mut now = before;
    for _ in 0..120 {
        now = halation(saved_edit(s, &path).await);
        if now != before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(now > before, "the click applied Club (its halation): {before} → {now}");
    s.shot("07e-look").await;
    s.press("Mod+z").await;
    for _ in 0..40 {
        if halation(saved_edit(s, &path).await) == before {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("Undo takes the look back off");
}

/// R11: a focused slider keeps its own keys (arrows) and every other shortcut still works (`\` = before,
/// Esc); after a drag too (the slider lets go of focus on pointerup).
async fn slider_focus_keeps_shortcuts(c: &mut Ctx) {
    let s = &c.s;
    edit_photo(s, 2).await;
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
    // Esc after the drag leaves Edit (Esc order: zoom, then crop or Edit, then the loupe).
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.develop') && !!document.querySelector('#viewer')", 3, TRUE).await;
}

/// The photo the Edit panel is on (its `view`, as the app passes it to commands).
async fn dev_path(s: &Session) -> Value {
    s.wait_js("document.querySelector('#viewer-canvas')?.dataset.path ?? null", 10, |v| v.is_string()).await
}

/// The photo this area edits (the last day's third, tile `k` = 2; others for their own steps),
/// straight in Edit by a deep link: its path as the app passes it to commands. Each step starts here
/// instead of from whatever the step before left on screen (its saved edit carries on, by design).
pub(super) async fn edit_photo(s: &Session, k: usize) -> Value {
    open_last_day(s).await;
    s.wait_js(ANALYSED, 30, TRUE).await; // a burst found late collapses tiles: indexes hold once it's in
    open_tile(s, k, "edit").await;
    let path = dev_path(s).await;
    // Its edit loaded: until then the panel is inert and a slider still shows its default, which a
    // step reading "the slider shows the saved value" took for loaded (reset_from_the_photo_menu set
    // exposure into the unloaded panel and nothing was saved).
    s.wait_js("!document.querySelector('.develop')?.inert", 10, TRUE).await;
    path
}

/// The same photo in the loupe (Edit off).
async fn loupe_photo(s: &Session, k: usize) {
    open_last_day(s).await;
    s.wait_js(ANALYSED, 30, TRUE).await;
    open_tile(s, k, "loupe").await;
}

/// The saved edit of `path` (`get_edit`).
async fn saved_edit(s: &Session, path: &Value) -> Value {
    s.js(&format!("return await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})")).await
}

/// Stream D: a slow drag (the hand stops longer than the save debounce between moves) is still one
/// undo step; Ctrl/⌘+Z goes back to where the drag began, redo to where it ended.
async fn drag_is_one_undo_step(c: &mut Ctx) {
    let s = &c.s;
    let path = edit_photo(s, 2).await;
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
    edit_photo(s, 2).await;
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
    let meta = s.shotseer_info(&jpgs[0]);
    assert!(meta.contains("taken: Some("), "export carries the shot time: {meta}");
    s.click("#export-close").await;
    s.wait_js("!document.querySelector('dialog#export')", 5, TRUE).await;
}

/// R opens the crop frame; 1:1, the straighten tool, then R again gives a square, straightened preview.
async fn crop_and_straighten(c: &mut Ctx) {
    let s = &c.s;
    edit_photo(s, 2).await;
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
    edit_photo(s, 2).await;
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
    let parity = parity(s).await;
    println!("gpu vs rust: {parity}");
    if std::env::var("SHOTSEER_E2E_DUMP").is_ok() {
        use base64::Engine as _;
        for (k, f) in [("__gpuUrl", "gpu.png"), ("__rustUrl", "rust.jpg")] {
            let u = s.js(&format!("return window.{k}")).await;
            let b64 = u.as_str().unwrap().split(',').nth(1).unwrap();
            std::fs::write(s.run().join(f), base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
        }
    }
    // The Linux route renders WebGL in software (Mesa llvmpipe under Xvfb), about one level darker.
    let bias = if s.route.platform == shotseer_e2e::Platform::Linux { 1.5 } else { 1.0 };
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
    let path = edit_photo(s, 2).await;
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

/// Cropping on a trackpad: a pinch zooms the photo and the crop frame together, around the fingers, and
/// pinching back returns to the whole photo; nothing is saved by zooming. WebDriver can't make a trackpad
/// pinch, so this sends the ctrl+wheel event a pinch arrives as (WebKit's `gesture*` path is the same
/// zoom function), at the overlay's centre.
async fn crop_pinch_zoom(c: &mut Ctx) {
    let s = &c.s;
    let path = edit_photo(s, 2).await;
    let before = saved_edit(s, &path).await["crop"].clone();
    s.press("r").await;
    s.wait_js("!!document.querySelector('.overlay .frame')", 10, TRUE).await;
    // While cropping, the Crop button is pressed (yellow) with its key hint on it: WCAG 2.2 AA there too
    // (the grey hint on the yellow was unreadable), in both themes.
    for theme in ["dark", "light"] {
        s.js(&format!("document.documentElement.dataset.theme = '{theme}'; return 1")).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        let v = s.axe(".develop").await;
        assert!(v.as_array().is_some_and(|l| l.is_empty()), "Edit while cropping ({theme}): {}", serde_json::to_string_pretty(&v).unwrap());
    }
    s.js("delete document.documentElement.dataset.theme; return 1").await;
    let rect = |sel: &str| {
        format!(
            "(() => {{ const r = document.querySelector('{sel}').getBoundingClientRect(); return [r.left, r.top, r.width, r.height]; }})()"
        )
    };
    let pic = "[data-pinch-pic]";
    s.js("document.querySelector('.viewer-stage :is(canvas, img):not(.under)').dataset.pinchPic = ''; return true").await;
    let fit = s.js(&format!("return {}", rect(".overlay"))).await;
    let pinch = |dy: i32| {
        format!(
            "const o = document.querySelector('.overlay').getBoundingClientRect(); document.querySelector('.viewer-stage').dispatchEvent(new WheelEvent('wheel', {{ deltaY: {dy}, ctrlKey: true, clientX: o.left + o.width / 2, clientY: o.top + o.height / 2, bubbles: true, cancelable: true }})); return true"
        )
    };
    s.js(&pinch(-100)).await;
    let zoomed = s.wait_js(&rect(".overlay"), 5, |v| v[2].as_f64().unwrap_or(0.0) > fit[2].as_f64().unwrap() * 2.0).await;
    let shown = s.js(&format!("return {}", rect(pic))).await;
    for i in 0..4 {
        let (a, b) = (zoomed[i].as_f64().unwrap(), shown[i].as_f64().unwrap());
        assert!((a - b).abs() < 2.0, "the crop frame sits on the zoomed photo: overlay {zoomed}, photo {shown}");
    }
    // Around the fingers: the overlay's centre stays where it was.
    let centre = |r: &Value, i: usize| r[i].as_f64().unwrap() + r[i + 2].as_f64().unwrap() / 2.0;
    assert!((centre(&zoomed, 0) - centre(&fit, 0)).abs() < 3.0 && (centre(&zoomed, 1) - centre(&fit, 1)).abs() < 3.0, "{fit} → {zoomed}");
    s.js(&pinch(400)).await;
    s.wait_js(&rect(".overlay"), 5, |v| (v[2].as_f64().unwrap_or(0.0) - fit[2].as_f64().unwrap()).abs() < 1.0).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.overlay')", 5, TRUE).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(saved_edit(s, &path).await["crop"], before, "zooming saved nothing");
    s.js("document.querySelectorAll('[data-pinch-pic]').forEach((e) => delete e.dataset.pinchPic); return true").await;
}

/// The GPU preview against the export renderer (Rust) for the photo in Edit, both shrunk to 96 px wide:
/// `{diff, signed, angle, exposure, gpu, rust, backend}` (or `{error}`). Two animation frames first: the
/// change that was just saved has its frame queued (`queueRender`), so the canvas read is the one drawn for it.
async fn parity(s: &Session) -> Value {
    s.js("window.__parity = null; (async () => { await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); const cv = document.querySelector('#viewer-canvas'), path = cv.dataset.path; const edit = await window.__TAURI__.core.invoke('get_edit', {path}); const url = await window.__TAURI__.core.invoke('develop_preview', {path, edit, max: 2400}); const im = new Image(); im.src = url; await im.decode(); const W = 96, H = Math.round(W * cv.height / cv.width); const shrink = (src, w, h) => { let cur = src, cw = src.width || src.naturalWidth, ch = src.height || src.naturalHeight; do { cw = Math.max(w, Math.round(cw / 2)); ch = Math.max(h, Math.round(ch / 2)); const k = document.createElement('canvas'); k.width = cw; k.height = ch; const g = k.getContext('2d'); g.imageSmoothingQuality = 'high'; g.drawImage(cur, 0, 0, cw, ch); cur = k; } while (cw > w || ch > h); return cur.getContext('2d').getImageData(0, 0, w, h).data; }; const px = (src) => shrink(src, W, H); const a = px(cv), b = px(im); let d = 0; const sg = [0, 0, 0]; for (let i = 0; i < a.length; i += 4) { for (let k = 0; k < 3; k++) { d += Math.abs(a[i+k] - b[i+k]); sg[k] += (a[i+k] - b[i+k]) / (W * H); } } window.__gpuUrl = cv.toDataURL('image/png'); window.__rustUrl = url; window.__parity = {diff: d / (W * H * 3), signed: sg.map(v => +v.toFixed(2)), angle: edit.angle, exposure: edit.exposure, gpu: [cv.width, cv.height], rust: [im.naturalWidth, im.naturalHeight], backend: cv.dataset.gpu}; })().catch(e => window.__parity = {error: String(e)}); return 1").await;
    s.wait_js("window.__parity", 30, |v| !v.is_null()).await
}

/// Rotate 90°: the key turns the photo (one undo step, "Rotate right"), the GPU preview still matches the
/// export renderer turned, and undo turns it back.
async fn rotate_quarter_turns(c: &mut Ctx) {
    let s = &c.s;
    let path = edit_photo(s, 2).await;
    s.press("Mod+Alt+]").await;
    s.wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).quarter ?? 0)()"), 10, |v| {
        v == &json!(1)
    })
    .await;
    let p = parity(s).await;
    println!("gpu vs rust, turned: {p}");
    assert!(p["diff"].as_f64().is_some_and(|d| d < 2.0), "turned, the GPU preview matches the export renderer: {p}");
    s.press("Mod+z").await;
    s.wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).quarter ?? 0)()"), 10, |v| {
        v == &json!(0)
    })
    .await;
}

/// Lightroom's snap: with a ratio locked (3:2 on a landscape photo), dragging a corner past the diagonal
/// turns the frame to portrait (2:3) and the ratio with it; Esc leaves the saved crop as it was. Real mouse.
async fn crop_corner_turns_portrait(c: &mut Ctx) {
    let s = &c.s;
    let path = edit_photo(s, 2).await;
    let before = saved_edit(s, &path).await["crop"].clone();
    s.press("r").await;
    s.wait_js("!!document.querySelector('.overlay .frame')", 10, TRUE).await;
    s.click(".develop .aspects button[data-ratio='1.5']").await;
    let frame = "(() => { const r = document.querySelector('.overlay .frame').getBoundingClientRect(); return [r.width, r.height]; })()";
    let wide = s.wait_js(frame, 5, |v| v[0].as_f64().unwrap_or(0.0) > v[1].as_f64().unwrap_or(1.0) * 1.3).await;
    // The bottom-right corner pulled far to the left, height kept: a tall shape from the top-left corner.
    let w = wide[0].as_f64().unwrap();
    s.drag(".overlay .handle.se", (0.5, 0.5), (-0.65 * w, 0.0)).await;
    let tall = s.wait_js(frame, 5, |v| v[1].as_f64().unwrap_or(0.0) > v[0].as_f64().unwrap_or(1.0) * 1.3).await;
    let ratio = s.js("return document.querySelector(\".develop .aspects button[data-ratio='1.5']\").textContent").await;
    assert_eq!(ratio, json!("2:3"), "the ratio turned with the frame ({wide} → {tall})");
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.overlay')", 5, TRUE).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(saved_edit(s, &path).await["crop"], before, "Esc kept the crop as it was");
}

/// J5-01: every export preset gives the right pixel size for a cropped and straightened photo: the
/// size applies to the crop (a square, −3°, of a 3000 × 2000 photo), never to the photo before it.
async fn export_sheet_sizes(c: &mut Ctx) {
    let s = &c.s;
    let path = edit_photo(s, 2).await;
    let edit = saved_edit(s, &path).await;
    assert!(edit["angle"].as_f64().unwrap() < -2.9, "the photo is straightened: {edit}");
    let crop: Vec<f64> = edit["crop"].as_array().expect("the photo is cropped").iter().map(|v| v.as_f64().unwrap()).collect();
    let local = s.route.local(path.as_str().unwrap());
    let (w0, h0) = shotseer::preview::jpeg_size(&std::fs::read(&local).unwrap_or_else(|e| panic!("{}: {e}", local.display()))).unwrap();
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
        let got = shotseer::preview::jpeg_size(&std::fs::read(&new).unwrap()).unwrap();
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
    edit_photo(s, 2).await;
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
    for ch in "shotseer2026".chars() {
        s.press(&ch.to_string()).await;
    }
    s.wait_js("document.querySelector('#export-mark-text').value", 5, |v| v == &json!("shotseer2026")).await;
    s.shot("07g-text-watermark").await;
    let marked = export().await;
    s.click("#export-mark").await;
    s.wait_js("!document.querySelector('#export-mark').checked", 5, TRUE).await;
    let plain = export().await;
    let (a, b) = (shotseer::preview::decode(&marked, 8192).unwrap(), shotseer::preview::decode(&plain, 8192).unwrap());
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

/// Stream WATERMARK: two watermarks set once in Settings (text typed with real keys, one bottom left,
/// one bottom right) start ticked in the Export sheet and land in their two corners: exported with
/// them and then with both unticked for this export, every pixel that differs sits in the bottom-left
/// or bottom-right corner, and both corners changed. Removed again in Settings, so later steps export
/// without them.
async fn saved_watermarks_from_settings(c: &mut Ctx) {
    let s = &c.s;
    settings_at(s, "watermarks").await;
    for (i, text, corner) in [(0, "aaa1", "bottom_left"), (1, "zzz2", "bottom_right")] {
        s.click("#set-mark-add-text").await;
        let field = format!("#set-mark-{i}-text");
        s.wait_js(&format!("!!document.querySelector('{field}')"), 5, TRUE).await;
        s.click(&field).await;
        for ch in text.chars() {
            s.press(&ch.to_string()).await;
        }
        s.wait_js(&format!("document.querySelector('{field}').value"), 5, |v| v == &json!(text)).await;
        s.js(&format!(
            "const e = document.querySelector('#set-mark-{i}-corner'); e.value = '{corner}'; e.dispatchEvent(new Event('change', {{bubbles: true}})); return 1"
        ))
        .await;
    }
    // The preview shows them together.
    s.wait_js("document.querySelector('#set-mark-preview')?.naturalWidth", 10, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.shot("07g2-settings-watermarks").await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;

    edit_photo(s, 2).await;
    s.click("#develop-export").await;
    s.wait_js("!!document.querySelector('dialog#export[open]')", 10, TRUE).await;
    s.click("#export-what-current").await;
    s.click("#export-preset-sharing").await;
    let ticked = s.js("return [0, 1].map(i => document.querySelector('#export-saved-mark-' + i)?.checked)").await;
    assert_eq!(ticked, json!([true, true]), "your watermarks start ticked");
    let ex_dir = s.run().join("Exports");
    let jpgs = || walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect::<Vec<_>>();
    let export = || async {
        let had = jpgs();
        s.click("#export-go").await;
        s.wait_js("(() => { const r = document.querySelector('#export-result'); return !!r && !document.querySelector('#export-progress') && r.textContent.includes('exported'); })()", 60, TRUE).await;
        jpgs().into_iter().find(|p| !had.contains(p)).expect("a new export")
    };
    let marked = export().await;
    s.click("#export-saved-mark-0").await;
    s.click("#export-saved-mark-1").await;
    s.wait_js("[0, 1].every(i => !document.querySelector('#export-saved-mark-' + i).checked)", 5, TRUE).await;
    let plain = export().await;
    let (a, b) = (shotseer::preview::decode(&marked, 8192).unwrap(), shotseer::preview::decode(&plain, 8192).unwrap());
    assert_eq!(a.dimensions(), b.dimensions());
    let (w, h) = a.dimensions();
    let (mut left, mut right, mut elsewhere) = (0u32, 0u32, vec![]);
    for (x, y, p) in a.enumerate_pixels() {
        let q = b.get_pixel(x, y);
        if (0..3).any(|k| (p[k] as i32 - q[k] as i32).abs() > 40) {
            match (x, y) {
                (x, y) if y > h * 3 / 4 && x < w * 2 / 5 => left += 1,
                (x, y) if y > h * 3 / 4 && x > w * 3 / 5 => right += 1,
                (x, y) => elsewhere.push((x, y)),
            }
        }
    }
    println!("  watermarks: {left} pixels bottom left, {right} bottom right, {} elsewhere in {w}×{h}", elsewhere.len());
    assert!(left > 200 && right > 200, "both were drawn: {left}, {right}");
    assert!(elsewhere.is_empty(), "only the two bottom corners changed: {:?}", &elsewhere[..elsewhere.len().min(5)]);
    s.click("#export-close").await;
    s.wait_js("!document.querySelector('dialog#export')", 5, TRUE).await;
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;

    // Removed again (in Settings, as a user would).
    settings_at(s, "watermarks").await;
    s.wait_js("!!document.querySelector('#settings[open] #set-mark-1-remove')", 5, TRUE).await;
    s.click("#set-mark-1-remove").await;
    s.click("#set-mark-0-remove").await;
    s.wait_js("!document.querySelector('#set-mark-0')", 5, TRUE).await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
}

/// Stream D2 (PIPE): the grid shows the edit. The straightened square crop made above is what its tile
/// shows (square, its edited picture swapped in after the camera's), unlike the camera's own picture
/// (3:2) and unlike an unedited neighbour, which stays as shot.
async fn edited_thumbnail_in_the_grid(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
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
}

/// A click zooms to 1:1 on the photo as edited (stream DESKUI: this one's straightened square crop at
/// full size, never the uncropped camera picture); Esc back to fit, Esc again to the grid (focus returns).
async fn zoom_and_back(c: &mut Ctx) {
    let s = &c.s;
    loupe_photo(s, 2).await;
    let full = "(() => { const i = document.querySelector('.viewer-stage.zoomed:not(.loading) img'); return i && i.complete && i.naturalWidth && i.src.includes('w=8192') ? {w: i.naturalWidth, h: i.naturalHeight, edited: i.src.includes('&e=')} : null; })()";
    s.click("#viewer-img").await;
    let z = s.wait_js(full, 30, Value::is_object).await;
    println!("  zoomed: {z}");
    assert!(
        z["edited"].as_bool().unwrap() && (z["w"].as_f64().unwrap() / z["h"].as_f64().unwrap() - 1.0).abs() < 0.02,
        "the edit's square crop, zoomed: {z}"
    );
    s.shot("07b-viewer-100").await;
    // A second click zooms back out (the pan once captured the pointer on every press, so the click
    // landed on the stage, not the picture, and was lost), and a third zooms in again.
    s.click("#viewer-img").await;
    s.wait_js("!document.querySelector('.viewer-stage').classList.contains('zoomed')", 5, TRUE).await;
    s.click("#viewer-img").await;
    s.wait_js(full, 30, Value::is_object).await;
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
    open_last_day(s).await;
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
    assert_eq!(ticked, json!(["profile", "light", "colour", "lens", "vignette", "retouch", "straighten"]), "crop and dust start unticked");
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

// ---------- the Spot tool (stream DUST2, J5-11) ----------

/// The photo's spots placed by hand (`get_edit`'s `spots` without `auto`).
async fn hand_spots(s: &Session, path: &Value) -> Vec<Value> {
    let e = saved_edit(s, path).await;
    e["spots"].as_array().cloned().unwrap_or_default().into_iter().filter(|p| p["auto"] != json!(true)).collect()
}

/// Wait until the saved hand spots satisfy `ok`; returns them.
async fn wait_spots(s: &Session, path: &Value, ok: impl Fn(&[Value]) -> bool, what: &str) -> Vec<Value> {
    for _ in 0..100 {
        let h = hand_spots(s, path).await;
        if ok(&h) {
            return h;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}: hand spots are {:?}", hand_spots(s, path).await);
}

/// J5-11: Q turns the Spot tool on (Edit opens on the straightened, cropped photo); a click on the
/// busiest texture of the view puts a hand spot there, with its source chosen nearby; its circle sits
/// where the click was (the view ⇄ sensor mapping through the crop, the straighten angle and the
/// lens); the count is said and shown; axe finds nothing on the tool in either theme.
async fn spot_tool_places_a_spot(c: &mut Ctx) {
    let s = &c.s;
    loupe_photo(s, 2).await;
    s.press("q").await;
    s.wait_js("!!document.querySelector('.develop') && !document.querySelector('.develop').inert && document.querySelector('#develop-spot-tool')?.getAttribute('aria-pressed') === 'true'", 10, TRUE).await;
    let path = dev_path(s).await;
    let e = saved_edit(s, &path).await;
    assert!(e["angle"].as_f64().unwrap() < -2.9 && !e["crop"].is_null(), "the straightened, cropped photo: {e}");
    let before = hand_spots(s, &path).await.len();
    s.wait_js("(() => { const v = document.querySelector('#viewer-canvas'); return !!document.querySelector('.spots') && !!v && !v.classList.contains('under') && v.width > 0; })()", 20, TRUE).await;
    // The busiest 1/40 × 1/40 cell of the view's middle (texture: whatever the heal puts there differs).
    let at = s.js("const cv = document.querySelector('#viewer-canvas'), W = 160, H = Math.round(W * cv.height / cv.width); const k = document.createElement('canvas'); k.width = W; k.height = H; const g = k.getContext('2d'); g.drawImage(cv, 0, 0, W, H); const d = g.getImageData(0, 0, W, H).data; let best = null; for (let y = Math.round(H * 0.25); y < H * 0.75; y += 2) for (let x = Math.round(W * 0.25); x < W * 0.75; x += 2) { let m = 0, q = 0, n = 0; for (let j = -2; j <= 2; j++) for (let i = -2; i <= 2; i++) { const p = ((y + j) * W + x + i) * 4, l = d[p] + d[p + 1] + d[p + 2]; m += l; q += l * l; n++; } const v = q / n - (m / n) ** 2; if (!best || v > best.v) best = {v, x: (x + 0.5) / W, y: (y + 0.5) / H}; } return best").await;
    let (fx, fy) = (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    println!("  busiest texture at {fx:.3}, {fy:.3} (variance {})", at["v"]);
    // A press and release without moving: a click at that point of the overlay (which covers the view).
    spot_op(s, s.drag(".spots", (fx, fy), (0.0, 0.0))).await;
    let h = wait_spots(s, &path, |h| h.len() == before + 1, "a spot added").await;
    let spot = h.last().unwrap();
    println!("  spot: {spot}");
    let heal = &spot["heal"];
    assert!(heal.is_object() && (heal["dx"].as_f64().unwrap() != 0.0 || heal["dy"].as_f64().unwrap() != 0.0), "a source: {spot}");
    assert!(spot["depth"].as_f64() == Some(0.0) && heal["fixed"] != json!(true), "chosen automatically: {spot}");
    // Its circle is where the click was.
    let off = s
        .wait_js(&format!("(() => {{ const o = document.querySelector('.spots').getBoundingClientRect(), b = [...document.querySelectorAll('.spots .spot')].at(-1)?.getBoundingClientRect(); return b ? Math.hypot(b.left + b.width / 2 - (o.left + {fx} * o.width), b.top + b.height / 2 - (o.top + {fy} * o.height)) : null; }})()"), 10, |v| v.is_number())
        .await;
    assert!(off.as_f64().unwrap() < 3.0, "the spot's circle sits where the click was: {off} px off");
    s.wait_js("document.querySelector('#develop-spot-count')?.textContent ?? ''", 5, |v| {
        v.as_str().is_some_and(|t| t.contains(&format!("{} spot", before + 1)))
    })
    .await;
    // Said once the live region settles (a moment after the change).
    s.wait_js("window.__announced.join(' | ')", 5, |v| {
        v.as_str().is_some_and(|t| t.contains("Spot added") && t.contains("placed by hand"))
    })
    .await;
    let name = s.js("return document.querySelector('.spots .spot')?.getAttribute('aria-label')").await;
    assert!(name.as_str().is_some_and(|n| n.starts_with("Spot 1 of ")), "{name}");
    s.shot("07i-spot-tool").await;
    let bad = super::a11y::axe_both_themes(s, "spot tool").await;
    assert!(bad.is_empty(), "accessibility violations:\n{}", bad.join("\n"));
}

/// Run a Spot tool action and wait until it is done and saved, its undo step named (the overlay's `data-done`).
async fn spot_op<F: std::future::Future<Output = ()>>(s: &Session, act: F) {
    let n = s.js("return +document.querySelector('.spots').dataset.done").await.as_i64().unwrap();
    act.await;
    s.wait_js(&format!("+(document.querySelector('.spots')?.dataset.done ?? -1) > {n}"), 20, TRUE).await;
}

/// The last undo label (the toast after Mod+z names what was undone).
async fn undo_says(s: &Session, words: &str) {
    s.press("Mod+z").await;
    s.wait_js("document.querySelector('#toast')?.textContent ?? ''", 10, |v| v.as_str().is_some_and(|t| t.contains(words))).await;
}

/// J5-11: each action on a hand spot is one undo step with its own words: a drag moves the spot (its
/// source chosen again), `]` makes it bigger, dragging the dashed source sets it by hand, H hides the
/// circles, arrows on the focused spot move it, Delete removes it; undo and redo take each back.
async fn spot_tool_moves_resizes_and_removes(c: &mut Ctx) {
    let s = &c.s;
    let path = dev_path(s).await;
    let n = hand_spots(s, &path).await.len();
    let last = || async { hand_spots(s, &path).await.last().cloned().unwrap() };
    let a = last().await;
    let spot = tag(s, "[...document.querySelectorAll('.spots .spot')].at(-1)", "the-spot").await;
    // Move: a drag on the circle.
    spot_op(s, s.drag(&spot, (0.5, 0.5), (40.0, 24.0))).await;
    let moved = wait_spots(s, &path, |h| h.len() == n && h[n - 1]["x"] != a["x"], "moved").await[n - 1].clone();
    println!("  moved: {} → {}", a["x"], moved["x"]);
    undo_says(s, "Spot moved").await;
    wait_spots(s, &path, |h| h[n - 1]["x"] == a["x"], "move undone").await;
    s.press("Mod+Shift+z").await;
    wait_spots(s, &path, |h| h[n - 1]["x"] == moved["x"], "move redone").await;
    // Bigger: ] with the spot selected.
    let r0 = moved["r"].as_f64().unwrap();
    spot_op(s, s.press("]")).await;
    let big = wait_spots(s, &path, |h| h[n - 1]["r"].as_f64().is_some_and(|r| r > r0 * 1.2), "bigger").await[n - 1].clone();
    assert!(big["heal"].is_object(), "still healed: {big}");
    undo_says(s, "Spot resized").await;
    wait_spots(s, &path, |h| h[n - 1]["r"].as_f64() == Some(r0), "resize undone").await;
    s.press("Mod+Shift+z").await;
    wait_spots(s, &path, |h| h[n - 1]["r"].as_f64().is_some_and(|r| r > r0 * 1.2), "resize redone").await;
    // The source, dragged by hand: kept where it was put.
    s.wait_js("!!document.querySelector('.spots .source')", 5, TRUE).await;
    spot_op(s, s.drag(".spots .source", (0.5, 0.5), (-36.0, 30.0))).await;
    let src = wait_spots(s, &path, |h| h[n - 1]["heal"]["fixed"] == json!(true), "source set by hand").await[n - 1].clone();
    println!("  source: {} → {}", big["heal"], src["heal"]);
    undo_says(s, "Spot source moved").await;
    wait_spots(s, &path, |h| h[n - 1]["heal"]["fixed"] != json!(true), "source undone").await;
    s.press("Mod+Shift+z").await;
    wait_spots(s, &path, |h| h[n - 1]["heal"]["fixed"] == json!(true), "source redone").await;
    // H hides the circles (the spots stay), H again shows them.
    s.press("h").await;
    s.wait_js("document.querySelectorAll('.spots .spot').length", 5, |v| v == &json!(0)).await;
    s.press("h").await;
    s.wait_js("document.querySelectorAll('.spots .spot').length", 5, |v| v.as_u64() == Some(n as u64)).await;
    // The keyboard: the focused spot moves with an arrow; its dragged source stays put.
    let x0 = src["x"].as_f64().unwrap();
    let spot = tag(s, "[...document.querySelectorAll('.spots .spot')].at(-1)", "the-spot-keys").await;
    spot_op(s, s.press_on(&spot, "ArrowRight")).await;
    let keyed =
        wait_spots(s, &path, |h| h[n - 1]["x"].as_f64().is_some_and(|x| (x - x0).abs() > 1e-4), "moved by a key").await[n - 1].clone();
    assert_eq!(keyed["heal"]["dx"], src["heal"]["dx"], "a dragged source stays where it was put");
    // Delete removes the selected spot; undo brings it back.
    spot_op(s, s.press("Delete")).await;
    wait_spots(s, &path, |h| h.len() == n - 1, "removed").await;
    s.wait_js("window.__announced.join(' | ')", 5, |v| v.as_str().is_some_and(|t| t.contains("Spot removed"))).await;
    undo_says(s, "Spot removed").await;
    wait_spots(s, &path, |h| h.len() == n, "removal undone").await;
    // History lists the steps in words.
    let hist = s.js("return await window.__TAURI__.core.invoke('edit_history', {path: document.querySelector('#viewer-canvas').dataset.path}).then(h => h.map(x => x.what))").await;
    for w in ["Spot added", "Spot moved", "Spot resized", "Spot source moved", "Spot removed"] {
        assert!(hist.as_array().unwrap().iter().any(|h| h.as_str() == Some(w)), "{w} in the history: {hist}");
    }
}

/// J5-11: hand spots render the same on the GPU (the preview) and in Rust (exports, thumbnails): a patch
/// round the spot compared at its own place in both renders, and the spot visibly changed it. The
/// spot sits on the busiest texture; its source is dragged to the smoothest place nearby, so the heal
/// changes the photo a lot there while the two renders (each sampling its own size of the photo) can
/// only differ by their resampling of a smooth patch.
async fn hand_spots_gpu_matches_rust(c: &mut Ctx) {
    let s = &c.s;
    s.wait_js("(() => { const v = document.querySelector('#viewer-canvas'); return !!v && !v.classList.contains('under') && v.width > 0 && document.querySelectorAll('.spots .spot').length > 0; })()", 10, TRUE).await;
    let path = dev_path(s).await;
    let n = hand_spots(s, &path).await.len();
    // Select the spot (its source shows), then find the smoothest place near it on the view.
    let spot = tag(s, "[...document.querySelectorAll('.spots .spot')].at(-1)", "parity-spot").await;
    s.click(&spot).await;
    s.wait_js("!!document.querySelector('.spots .source')", 5, TRUE).await;
    let by = s.js("const cv = document.querySelector('#viewer-canvas'), o = document.querySelector('.spots').getBoundingClientRect(); const b = document.querySelector('[data-e2e=parity-spot]').getBoundingClientRect(), q = document.querySelector('.spots .source').getBoundingClientRect(); const cx = (b.left + b.width / 2 - o.left) / o.width, cy = (b.top + b.height / 2 - o.top) / o.height; const W = 160, H = Math.round(W * cv.height / cv.width); const k = document.createElement('canvas'); k.width = W; k.height = H; const g = k.getContext('2d'); g.drawImage(cv, 0, 0, W, H); const d = g.getImageData(0, 0, W, H).data; let best = null; for (let y = 6; y < H - 6; y++) for (let x = 6; x < W - 6; x++) { const dist = Math.hypot(x / W - cx, (y / H - cy) * H / W); if (dist < 0.05 || dist > 0.15) continue; let m = 0, s2 = 0, n = 0; for (let j = -4; j <= 4; j++) for (let i = -4; i <= 4; i++) { const p = ((y + j) * W + x + i) * 4, l = d[p] + d[p + 1] + d[p + 2]; m += l; s2 += l * l; n++; } const v = s2 / n - (m / n) ** 2; if (!best || v < best.v) best = {v, x: (x + 0.5) / W, y: (y + 0.5) / H}; } return {dx: o.left + best.x * o.width - (q.left + q.width / 2), dy: o.top + best.y * o.height - (q.top + q.height / 2), v: best.v}").await;
    println!("  source to the smoothest place nearby: {by}");
    spot_op(s, s.drag(".spots .source", (0.5, 0.5), (by["dx"].as_f64().unwrap(), by["dy"].as_f64().unwrap()))).await;
    wait_spots(s, &path, |h| h.len() == n && h[n - 1]["heal"]["fixed"] == json!(true), "source on the smooth place").await;
    // A moment for the last save to be drawn.
    tokio::time::sleep(Duration::from_millis(600)).await;
    s.js("window.__spotParity = null; (async () => { const cv = document.querySelector('#viewer-canvas'), path = cv.dataset.path; const edit = await window.__TAURI__.core.invoke('get_edit', {path}); const bare = {...edit, spots: edit.spots.filter(p => p.auto)}; const load = async (e) => { const im = new Image(); im.src = await window.__TAURI__.core.invoke('develop_preview', {path, edit: e, max: 2400}); await im.decode(); return im; }; const [rust, plain] = [await load(edit), await load(bare)]; const o = document.querySelector('.spots').getBoundingClientRect(); const P = 12; const patch = (src, cx, cy, r) => { const W = src.naturalWidth || src.width, H = src.naturalHeight || src.height; const k = document.createElement('canvas'); k.width = P; k.height = P; const g = k.getContext('2d'); g.imageSmoothingQuality = 'high'; const R = Math.max(2, 1.5 * r * W); g.drawImage(src, cx * W - R, cy * H - R, 2 * R, 2 * R, 0, 0, P, P); return g.getImageData(0, 0, P, P).data; }; const res = []; for (const b of document.querySelectorAll('.spots .spot')) { const r = b.getBoundingClientRect(), d = parseFloat(b.style.getPropertyValue('--d')) / 2; const cx = (r.left + r.width / 2 - o.left) / o.width, cy = (r.top + r.height / 2 - o.top) / o.height, rad = d / o.width; if (cx < 0.05 || cy < 0.05 || cx > 0.95 || cy > 0.95) continue; const a = patch(cv, cx, cy, rad), ru = patch(rust, cx, cy, rad), pl = patch(plain, cx, cy, rad); let dg = 0, dp = 0; const sg = [0, 0, 0]; for (let i = 0; i < a.length; i += 4) for (let k = 0; k < 3; k++) { dg += Math.abs(a[i + k] - ru[i + k]); dp += Math.abs(ru[i + k] - pl[i + k]); sg[k] += (a[i + k] - ru[i + k]) / (P * P); } res.push({gpuVsRust: dg / (P * P * 3), spotEffect: dp / (P * P * 3), signed: sg.map(v => +v.toFixed(2)), at: [+cx.toFixed(3), +cy.toFixed(3)], r: rad}); } window.__spotParity = {spots: res, gpu: [cv.width, cv.height], rust: [rust.naturalWidth, rust.naturalHeight]}; })().catch(e => window.__spotParity = {error: String(e)}); return 1").await;
    let r = s.wait_js("window.__spotParity", 30, |v| !v.is_null()).await;
    println!("  hand spots, gpu vs rust: {r}");
    let spots = r["spots"].as_array().unwrap_or_else(|| panic!("{r}"));
    assert!(!spots.is_empty(), "a spot inside the view: {r}");
    let bias = if s.route.platform == shotseer_e2e::Platform::Linux { 1.5 } else { 1.0 };
    for p in spots {
        assert!(p["gpuVsRust"].as_f64().is_some_and(|d| d < 3.0), "the preview's spot matches the export renderer's: {p}");
        assert!(p["signed"].as_array().is_some_and(|v| v.iter().all(|x| x.as_f64().unwrap_or(9.0).abs() < bias + 0.5)), "{p}");
        assert!(
            p["spotEffect"].as_f64().is_some_and(|d| d > 3.0 * p["gpuVsRust"].as_f64().unwrap() && d > 3.0),
            "the spot changed the photo there: {p}"
        );
    }
    // Out of the tool (Q again) and Edit, back to the grid, as the next steps expect.
    s.press("q").await;
    s.wait_js("!document.querySelector('.spots')", 5, TRUE).await;
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

// ---------- small leftovers (stream DUST2) ----------

/// Settings › Exports go to: an export without a folder of its own lands there, by year and day;
/// "Beside the library" puts it back.
async fn exports_folder_from_settings(c: &mut Ctx) {
    let s = &c.s;
    let elsewhere = s.app(&["Exports elsewhere"]);
    settings_at(s, "develop").await;
    s.js(&format!(
        "const i = document.querySelector('#set-exports'); i.value = {}; i.dispatchEvent(new Event('change', {{bubbles: true}})); return 1",
        json!(elsewhere)
    ))
    .await;
    s.wait_js("!!document.querySelector('#set-exports-default')", 5, TRUE).await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
    loupe_photo(s, 3).await;
    s.press("Mod+Shift+e").await;
    s.wait_js("!!document.querySelector('dialog#export[open]')", 10, TRUE).await;
    s.click("#export-what-current").await;
    s.click("#export-preset-sharing").await;
    let folder = s
        .wait_js("document.querySelector('#export-folder')?.textContent ?? ''", 10, |v| {
            v.as_str().is_some_and(|t| t.contains("Exports elsewhere"))
        })
        .await;
    println!("  export folder: {folder}");
    s.click("#export-go").await;
    s.wait_js("(() => { const r = document.querySelector('#export-result'); return !!r && !document.querySelector('#export-progress') && r.textContent.includes('exported'); })()", 60, TRUE).await;
    let local = s.run().join("Exports elsewhere");
    let jpgs: Vec<PathBuf> = walk_files(&local).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
    assert_eq!(jpgs.len(), 1, "one export under {}: {jpgs:?}", local.display());
    let rel = jpgs[0].strip_prefix(&local).unwrap();
    assert_eq!(rel.components().count(), 3, "by year and day: {}", rel.display());
    s.click("#export-close").await;
    s.wait_js("!document.querySelector('dialog#export')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    // Back beside the library.
    settings_at(s, "develop").await;
    s.wait_js("!!document.querySelector('#set-exports-default')", 5, TRUE).await;
    s.click("#set-exports-default").await;
    s.wait_js("document.querySelector('#set-exports').value === '' && !document.querySelector('#set-exports-default')", 5, TRUE).await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
    let saved = s.js("return (await window.__TAURI__.core.invoke('app_info')).settings.exports ?? null").await;
    assert!(saved.is_null(), "the default again: {saved}");
}

/// J5-18: Save frame on a clip writes the frame on screen as a JPEG beside the clip, with the clip's
/// time moved on to the frame; the day shows it.
async fn save_frame_beside_the_clip(c: &mut Ctx) {
    let s = &c.s;
    let clip = lib_path(s, "C2039.MP4");
    s.open(&lib_file(s, "C2039.MP4"), "loupe").await;
    s.wait_js("!!document.querySelector('#viewer .player video') && document.querySelector('.player video').readyState >= 1", 30, TRUE)
        .await;
    // Ten frames on (the player's `.` key), paused: the frame at 0.4 s.
    for _ in 0..10 {
        s.press_on(".player", ".").await;
    }
    let at = s
        .wait_js("document.querySelector('.player video').currentTime", 10, |v| v.as_f64().is_some_and(|t| t > 0.2))
        .await
        .as_f64()
        .unwrap();
    s.click("#viewer-save-frame").await;
    let toast = s
        .wait_js("document.querySelector('#toast')?.textContent ?? ''", 60, |v| {
            v.as_str().is_some_and(|t| t.contains("Saved the frame") || t.contains("Couldn't"))
        })
        .await;
    println!("  {toast} (player at {at:.2} s)");
    assert!(toast.as_str().unwrap().contains("Saved the frame"), "{toast}");
    let dir = clip.parent().unwrap();
    let frames: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("C2039_frame_")))
        .collect();
    assert_eq!(frames.len(), 1, "one frame beside the clip: {frames:?}");
    let info = s.shotseer_info(&frames[0]);
    assert!(info.contains("taken: Some("), "it carries the clip's time: {info}");
    let (w, h) = shotseer::preview::jpeg_size(&std::fs::read(&frames[0]).unwrap()).unwrap();
    assert!(w >= 640 && h >= 360, "the frame at the clip's size: {w}×{h}");
    // The day has it (it was shot within a second of the clip's start, so it stacks with the clip).
    let name = frames[0].file_name().unwrap().to_string_lossy().into_owned();
    let day_rel: Vec<String> =
        dir.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let day = s.app(&day_rel.iter().map(String::as_str).collect::<Vec<_>>());
    let listed = s
        .js(&format!(
            "return (await window.__TAURI__.core.invoke('library_day', {{path: {}}})).flatMap(x => x.files.map(f => f.name))",
            json!(day)
        ))
        .await;
    assert!(listed.as_array().is_some_and(|l| l.iter().any(|n| n.as_str() == Some(&name))), "the day lists {name}: {listed}");
    // The library's day without the frame again (other areas count its clips' days).
    std::fs::remove_file(&frames[0]).unwrap();
}

/// Collect every picture the loupe's `#viewer-img` shows from now on (its first `src` and each change),
/// in `window.__e2eSrcs`.
const WATCH_SRCS: &str = "window.__e2eSrcs = []; window.__e2eObs?.disconnect(); const seen = (i) => { if (i && i.id === 'viewer-img' && i.getAttribute('src')) window.__e2eSrcs.push(i.getAttribute('src')); }; \
    window.__e2eObs = new MutationObserver((ms) => { for (const m of ms) { if (m.type === 'attributes') seen(m.target); else for (const n of m.addedNodes) if (n.nodeType === 1) { seen(n); n.querySelectorAll?.('#viewer-img').forEach(seen); } } }); \
    window.__e2eObs.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['src'] }); return 1";

/// A thumbnail address without the edit (`thumb://…?w=…` with no `&e=`): the camera's picture.
const PLAIN: &str = "(u) => /[?&]w=\\d+/.test(u) && !/[?&]e=/.test(u) && !/[?&]d=1/.test(u)";

/// Stream DESKUI: a turned and cropped photo zoomed at a known point (the middle, Z) shows the same part
/// of the photo as the edit's render there: the full-size picture is the edit (its turned, cropped
/// shape at every pixel the crop has), its middle is under the middle of the view, and its pixels there
/// match the fit view's rendered picture. Opening an edited photo never shows the camera's picture
/// first, in the loupe or in Edit; Ctrl/⌘ + = and − step through the zoom levels.
async fn zoom_shows_the_edit_as_rendered(c: &mut Ctx) {
    let s = &c.s;
    // Turn photo 6 right and crop it with the frame swapped (a landscape 3:2 inside the turned portrait).
    edit_photo(s, 5).await;
    s.wait_js(
        "(() => { const v = document.querySelector('#viewer-canvas'); return !!v && !v.classList.contains('under') && v.width > 0; })()",
        20,
        TRUE,
    )
    .await;
    let path = dev_path(s).await;
    s.press("Mod+Alt+]").await;
    s.wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).quarter ?? 0)()"), 10, |v| {
        v == &json!(1)
    })
    .await;
    s.press("r").await;
    s.wait_js("!!document.querySelector('.overlay')", 5, TRUE).await;
    s.press("x").await;
    s.press("Enter").await;
    let crop = s
        .wait_js(&format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).crop)()"), 10, |v| !v.is_null())
        .await;
    println!("  turned and cropped: {crop}");
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;

    // Opened again: every picture shown is the edit (the tile's, then the 2560 px render).
    s.js(WATCH_SRCS).await;
    let t = tag(s, "document.querySelectorAll('#main .tile')[5]", "zoom-tile").await;
    s.double_click(&t).await;
    let fit = s
        .wait_js(
            "(() => { const i = document.querySelector('#viewer-img'); return i && i.complete && i.naturalWidth && i.src.includes('w=2560') && i.src.includes('&e=') ? {w: i.naturalWidth, h: i.naturalHeight, src: i.src} : null; })()",
            30,
            Value::is_object,
        )
        .await;
    let srcs = s.js("return window.__e2eSrcs").await;
    println!("  opened: {srcs}");
    let plain = s.js(&format!("return window.__e2eSrcs.filter({PLAIN})")).await;
    assert_eq!(plain, json!([]), "the loupe showed the camera's picture of an edited photo: {srcs}");
    let (fw, fh) = (fit["w"].as_f64().unwrap(), fit["h"].as_f64().unwrap());
    assert!((fw / fh - 1.5).abs() < 0.03 && fw <= 2002.0, "the turned 3:2 crop of a 3000×2000 photo is at most 2000 wide: {fit}");

    // Z: the chosen level (1:1) about the middle.
    s.press("z").await;
    let z = s
        .wait_js(
            "(() => { const st = document.querySelector('.viewer-stage'), i = document.querySelector('#viewer-img'); \
             if (!st.classList.contains('zoomed') || st.classList.contains('loading') || !i.src.includes('w=8192') || !i.complete || !i.naturalWidth) return null; \
             const r = i.getBoundingClientRect(), sr = st.getBoundingClientRect(); \
             return {w: i.naturalWidth, h: i.naturalHeight, src: i.src, fx: (sr.left + st.clientWidth / 2 - r.left) / r.width, fy: (sr.top + st.clientHeight / 2 - r.top) / r.height, \
               x0: Math.max(0, (sr.left - r.left) / r.width), y0: Math.max(0, (sr.top - r.top) / r.height), x1: Math.min(1, (sr.left + st.clientWidth - r.left) / r.width), y1: Math.min(1, (sr.top + st.clientHeight - r.top) / r.height), level: document.querySelector('#viewer-zoom').value}; })()",
            30,
            Value::is_object,
        )
        .await;
    println!("  zoomed: {z}");
    let (zw, zh) = (z["w"].as_f64().unwrap(), z["h"].as_f64().unwrap());
    assert!(z["src"].as_str().unwrap().contains("&e="), "zoomed on the edit: {z}");
    assert!(
        (zw / zh - fw / fh).abs() < 0.02 && zw >= fw - 2.0 && zw <= 2002.0,
        "the full-size picture has the edit's turned, cropped shape: {z} (fit {fit})"
    );
    assert!(
        (z["fx"].as_f64().unwrap() - 0.5).abs() < 0.02 && (z["fy"].as_f64().unwrap() - 0.5).abs() < 0.02,
        "its middle is under the view's middle: {z}"
    );
    assert_eq!(z["level"], json!("1"), "the picker says 1:1");
    // The part on screen against the same part of the render in the fit view.
    s.js(&format!(
        "window.__e2eZoomCmp = null; (async () => {{ const load = async (u) => {{ const im = new Image(); im.crossOrigin = 'anonymous'; im.src = u; await im.decode(); return im; }}; \
         const z = {z}; const a = await load(z.src), b = await load({fs}); const N = 24; \
         const part = (im) => {{ const k = document.createElement('canvas'); k.width = N; k.height = N; const g = k.getContext('2d'); g.imageSmoothingQuality = 'high'; \
           g.drawImage(im, z.x0 * im.naturalWidth, z.y0 * im.naturalHeight, (z.x1 - z.x0) * im.naturalWidth, (z.y1 - z.y0) * im.naturalHeight, 0, 0, N, N); return g.getImageData(0, 0, N, N).data; }}; \
         const p = part(a), q = part(b); let d = 0; for (let i = 0; i < p.length; i += 4) for (let k = 0; k < 3; k++) d += Math.abs(p[i + k] - q[i + k]); \
         window.__e2eZoomCmp = {{diff: d / (N * N * 3)}}; }})().catch((e) => window.__e2eZoomCmp = {{error: String(e)}}); return 1",
        fs = json!(fit["src"])
    ))
    .await;
    let cmp = s.wait_js("window.__e2eZoomCmp", 30, |v| !v.is_null()).await;
    println!("  zoomed part vs the render there: {cmp}");
    assert!(cmp["diff"].as_f64().is_some_and(|d| d < 8.0), "the zoomed view shows the render's part of the photo: {cmp}");
    s.shot("07i-zoom-edit-1to1").await;
    // Ctrl/⌘ + = and −: a level at a time up to 2:1 and back to 1:1. Fill sits between them when the
    // view is bigger than the picture at 1:1 (a Retina Mac: 2000 px in a 2280 px view), not on 1× screens.
    let zoom = "document.querySelector('#viewer-zoom').value";
    let fill_between = s
        .js("const st = document.querySelector('.viewer-stage'), i = st.querySelector('img'), d = devicePixelRatio; const k = Math.max(st.clientWidth * d / i.naturalWidth, st.clientHeight * d / i.naturalHeight); return k > 1.01 && k < 1.98")
        .await
        == json!(true);
    let ups: &[&str] = if fill_between { &["fill", "2"] } else { &["2"] };
    for want in ups {
        s.press("Mod+=").await;
        s.wait_js(zoom, 5, |v| v == &json!(want)).await;
    }
    for want in ups.iter().rev().skip(1).chain(&["1"]) {
        s.press("Mod+-").await;
        s.wait_js(zoom, 5, |v| v == &json!(want)).await;
    }
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.viewer-stage').classList.contains('zoomed')", 5, TRUE).await;

    // Edit: no frame of the photo unedited before the GPU's own.
    s.js(WATCH_SRCS).await;
    s.press("d").await;
    s.wait_js(
        "(() => { const v = document.querySelector('#viewer-canvas'); return !!v && !v.classList.contains('under') && v.width > 0; })()",
        20,
        TRUE,
    )
    .await;
    let plain = s.js(&format!("return window.__e2eSrcs.filter({PLAIN})")).await;
    assert_eq!(plain, json!([]), "Edit showed the camera's picture before its own: {}", s.js("return window.__e2eSrcs").await);
    // Put the photo back as it was for the steps after (Reset: crop, straighten and the turn).
    s.press("Mod+Shift+r").await;
    s.wait_js(&format!("(async () => {{ const e = await window.__TAURI__.core.invoke('get_edit', {{path: {path}}}); return !e.crop && !(e.quarter ?? 0); }})()"), 10, TRUE).await;
    s.js("window.__e2eObs?.disconnect(); return 1").await;
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}
