//! Editing as an agent (stream AIEDIT, ADR 0019 addendum): the owner marks subjects by hand in Edit
//! and the agent's `siftshot look` reports them; an agent's suggested edits (made with the CLI, as an
//! agent does) show as a badge on their tiles, can be seen over the photo (Y, drawn on the GPU as the
//! Rust renderer draws it), applied (Shift+Y) and dismissed, each one undo step; "Apply all
//! suggestions" applies a day's.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, subjects_marked_by_hand_reach_look);
    step!(c, suggested_edit_badge_apply_dismiss_undo);
}

/// The day these steps use (index among the photo library's day cards), chosen once: the first, from
/// the last card back, with at least five photos (the library also has short days other areas made).
static DAY_CARD: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);

const PHOTO_TILES: &str = "[...document.querySelectorAll('#main .tile')].filter(t => !t.querySelector('.video-mark'))";

/// The photo library's day in the grid, read again (a suggestion made outside shows its badge).
async fn day_again(s: &Session) {
    for _ in 0..4 {
        if s.js("return !!document.querySelector('#viewer')").await != json!(true) {
            break;
        }
        s.press("Escape").await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    s.click("#libraries li:first-child button").await;
    let n = s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await.as_i64().unwrap();
    let open = |i: i64| async move {
        let card = tag(s, &format!("document.querySelectorAll('.day-card')[{i}]"), "aiedit-day").await;
        s.click(&card).await;
        s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
        s.js(&format!("return {PHOTO_TILES}.length")).await.as_u64().unwrap_or(0)
    };
    let mut k = DAY_CARD.load(std::sync::atomic::Ordering::SeqCst);
    if k < 0 {
        for i in (0..n).rev() {
            if open(i).await >= 5 {
                k = i;
                break;
            }
            s.click("#libraries li:first-child button").await;
            s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
        }
        assert!(k >= 0, "a day with five photos");
        DAY_CARD.store(k, std::sync::atomic::Ordering::SeqCst);
    } else {
        open(k).await;
    }
    s.wait_js(&format!("{PHOTO_TILES}.slice(0, 5).every(t => t.querySelector('img.loaded'))"), 20, TRUE).await;
}

/// The `k`th photo tile of the day (clips left out), tagged `name`.
async fn photo_tile(s: &Session, k: usize, name: &str) -> String {
    tag(s, &format!("{PHOTO_TILES}[{k}]"), name).await
}

/// Open a tile in Edit; its path as the app passes it to commands.
async fn edit_tile(s: &Session, tile: &str) -> Value {
    s.double_click(tile).await;
    s.wait_js("!!document.querySelector('#viewer')", 5, TRUE).await;
    if s.js("return !!document.querySelector('.develop')").await != json!(true) {
        s.press("d").await;
    }
    s.wait_js("!!document.querySelector('.develop') && !document.querySelector('.develop').inert", 10, TRUE).await;
    s.wait_js("document.querySelector('#viewer-canvas')?.dataset.path ?? null", 10, |v| v.is_string()).await
}

/// The siftshot CLI (as an agent runs it) on a photo the app named; its JSON.
fn cli(s: &Session, args: &[&str], photo: &Value) -> Value {
    let p = s.route.local(photo.as_str().unwrap());
    let o = std::process::Command::new(s.route.cli())
        .args(args)
        .arg(&p)
        .arg("--json")
        .env("SIFTSHOT_CONFIG", s.run().join("settings.json"))
        .env("SIFTSHOT_FACES", "off")
        .env("SIFTSHOT_TEST_INSTANCE", "1")
        .output()
        .expect("siftshot");
    let out = String::from_utf8_lossy(&o.stdout);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("siftshot {args:?}: {e}: {out} {}", String::from_utf8_lossy(&o.stderr)))
}

/// Wait until the CLI reports `n` marked subjects; returns them.
async fn wait_subjects(s: &Session, photo: &Value, n: usize, what: &str) -> Vec<Value> {
    for _ in 0..100 {
        let v = cli(s, &["subjects"], photo);
        let l = v["subjects"].as_array().cloned().unwrap_or_default();
        if l.len() == n {
            return l;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}: {}", cli(s, &["subjects"], photo));
}

/// Run a subject action and wait until it is saved (the overlay's `data-done`).
async fn subject_op<F: std::future::Future<Output = ()>>(s: &Session, act: F) {
    let n = s.js("return +document.querySelector('.subjects').dataset.done").await.as_i64().unwrap();
    act.await;
    s.wait_js(&format!("+(document.querySelector('.subjects')?.dataset.done ?? -1) > {n}"), 20, TRUE).await;
}

/// O turns on Subjects; a click marks one, a drag marks one sized by the drag; the CLI's `subjects` and
/// `look` report both as the owner's (in the cropped frame); Undo/Redo take a mark back and forth; the
/// keyboard moves the focused mark, Delete removes it; axe finds nothing in either theme.
async fn subjects_marked_by_hand_reach_look(c: &mut Ctx) {
    let s = &c.s;
    day_again(s).await;
    let tile = photo_tile(s, 3, "subject-tile").await;
    let path = edit_tile(s, &tile).await;
    // A clean start (the step can be repeated: SIFTSHOT_E2E_REPEAT), then the photo opened again.
    cli(s, &["subjects", "--set", "[]", "--yes"], &path);
    day_again(s).await;
    let tile = photo_tile(s, 3, "subject-tile-2").await;
    let path = edit_tile(s, &tile).await;
    let none = cli(s, &["subjects"], &path);
    assert_eq!(none["subjects"], json!([]), "{none}");
    s.press("o").await;
    s.wait_js(
        "!!document.querySelector('.subjects') && document.querySelector('#develop-subject-tool')?.getAttribute('aria-pressed') === 'true'",
        10,
        TRUE,
    )
    .await;
    s.wait_js(
        "(() => { const v = document.querySelector('#viewer-canvas'); return !!v && !v.classList.contains('under') && v.width > 0; })()",
        20,
        TRUE,
    )
    .await;
    // A click (no move): a mark of the default size where the click was.
    subject_op(s, s.drag(".subjects", (0.3, 0.55), (0.0, 0.0))).await;
    let one = wait_subjects(s, &path, 1, "a click marks a subject").await;
    assert!((one[0]["x"].as_f64().unwrap() - 0.3).abs() < 0.02 && (one[0]["y"].as_f64().unwrap() - 0.55).abs() < 0.02, "{one:?}");
    // A drag: centred where it began, sized by how far it went.
    subject_op(s, s.drag(".subjects", (0.7, 0.4), (60.0, 0.0))).await;
    let two = wait_subjects(s, &path, 2, "a drag marks a sized subject").await;
    let long = s
        .js("const r = document.querySelector('.subjects').getBoundingClientRect(); return Math.max(r.width, r.height)")
        .await
        .as_f64()
        .unwrap();
    let r = two[1]["r"].as_f64().unwrap();
    assert!((r - 60.0 / long).abs() < 0.02, "the drag sized it: r {r}, want {}", 60.0 / long);
    s.wait_js("document.querySelector('#develop-subject-count')?.textContent ?? ''", 5, |v| {
        v.as_str().is_some_and(|t| t.contains("2 subjects"))
    })
    .await;
    // The agent's look reports them as the owner's, in the cropped frame.
    let look = cli(s, &["look", "--size", "256", "--out", s.run().join("look").to_str().unwrap()], &path);
    let f = &look["frames"][0];
    assert_eq!(f["subjects_marked"], json!(true), "{f}");
    assert_eq!(f["subjects"].as_array().map(Vec::len), Some(2), "{f}");
    assert!((f["subjects"][0]["x"].as_f64().unwrap() - 0.3).abs() < 0.02, "{f}");
    assert!(std::path::Path::new(f["preview"].as_str().unwrap()).is_file(), "{f}");
    // Undo takes the drag's mark back, Redo makes it again.
    s.press("Mod+z").await;
    s.wait_js("document.querySelector('#toast')?.textContent ?? ''", 10, |v| v.as_str().is_some_and(|t| t.contains("Subject added"))).await;
    wait_subjects(s, &path, 1, "undone").await;
    s.press("Mod+Shift+z").await;
    wait_subjects(s, &path, 2, "redone").await;
    // The keyboard: the focused mark moves with an arrow; Delete removes it; Undo brings it back.
    s.wait_js("document.querySelectorAll('.subjects .subject').length", 5, |v| v.as_u64() == Some(2)).await;
    let mark = tag(s, "document.querySelectorAll('.subjects .subject')[0]", "subject-0").await;
    let x0 = one[0]["x"].as_f64().unwrap();
    subject_op(s, s.press_on(&mark, "ArrowRight")).await;
    let moved = wait_subjects(s, &path, 2, "moved").await;
    assert!(moved[0]["x"].as_f64().unwrap() > x0 + 1e-3, "moved right: {moved:?}");
    subject_op(s, s.press("Delete")).await;
    wait_subjects(s, &path, 1, "removed").await;
    s.wait_js("window.__announced.join(' | ')", 5, |v| v.as_str().is_some_and(|t| t.contains("Subject removed"))).await;
    s.press("Mod+z").await;
    wait_subjects(s, &path, 2, "removal undone").await;
    s.shot("07m-subjects").await;
    let bad = super::a11y::axe_both_themes(s, "subjects").await;
    assert!(bad.is_empty(), "accessibility violations:\n{}", bad.join("\n"));
    s.press("o").await;
    s.wait_js("!document.querySelector('.subjects')", 5, TRUE).await;
}

/// The saved edit of `path` (`get_edit`).
async fn saved(s: &Session, path: &Value) -> Value {
    s.js(&format!("return await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})")).await
}

/// Suggestions made by the CLI (as an agent makes them) badge their tiles; Y shows one over the photo
/// (the GPU drawing it as the Rust renderer does: process 2's mask, blacks, roll-off, purple, skin, and
/// process 3's Pop and Sheen through the mask, process 4's Mist, process 5's Halation);
/// Shift+Y applies it, keeping the crop, as one undo step; Undo brings the suggestion back, Redo applies
/// it again; Dismiss forgets one (Undo: back); "Apply all suggestions" applies the day's in one step.
async fn suggested_edit_badge_apply_dismiss_undo(c: &mut Ctx) {
    let s = &c.s;
    day_again(s).await;
    let a_tile = photo_tile(s, 3, "sug-a").await;
    let a = edit_tile(s, &a_tile).await;
    day_again(s).await;
    let b_tile = photo_tile(s, 4, "sug-b").await;
    let b = edit_tile(s, &b_tile).await;
    let params = r#"{"exposure":0.8,"blacks":-40,"rolloff":50,"purple_sat":-30,"purple_lum":-10,"skin_lum":12,"mask":{"ellipses":[{"cx":0.55,"cy":0.47,"rx":0.26,"ry":0.32}],"ev":1.3,"subject":"people","faces":[{"cx":0.3,"cy":0.35,"rx":0.08,"ry":0.1}]},"pop":60,"sheen":50,"mist":60,"halation":60}"#;
    for p in [&a, &b] {
        let v = cli(s, &["suggest-edit", "--params", params, "--reason", "e2e: brighter people, darker edges", "--yes"], p);
        assert_eq!(v["by"], json!("agent"), "{v}");
    }
    let before_a = saved(s, &a).await;
    // The day read again: both tiles carry the badge.
    day_again(s).await;
    s.wait_js("document.querySelectorAll('#main .tile .suggested[data-suggestion=ready]').length", 10, |v| v.as_u64() == Some(2)).await;
    s.wait_js("!!document.querySelector('#apply-suggestions')", 5, TRUE).await;
    s.shot("07n-suggestion-badges").await;
    // Edit on a: the suggestion with its reason; Y shows it.
    let a_tile = photo_tile(s, 3, "sug-a2").await;
    edit_tile(s, &a_tile).await;
    s.wait_js("document.querySelector('#develop-suggestion-reason')?.textContent ?? ''", 10, |v| {
        v.as_str().is_some_and(|t| t.contains("darker edges"))
    })
    .await;
    s.press("y").await;
    s.wait_js("!!document.querySelector('#viewer-suggestion') && document.querySelector('#develop-suggestion-show')?.getAttribute('aria-pressed') === 'true'", 5, TRUE).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    // GPU vs Rust on the suggested (graded, popped, misted: process 4) edit, at 96 px for the overall
    // match, and at 256 px for Pop and Sheen, and for Mist: the GPU must be nearer the Rust render with
    // them than without them.
    s.js(r#"window.__sugParity = null; (async () => {
      const cv = document.querySelector('#viewer-canvas'), path = cv.dataset.path;
      const g = await window.__TAURI__.core.invoke('get_suggestion', {path});
      const load = async (edit) => { const im = new Image(); im.src = await window.__TAURI__.core.invoke('develop_preview', {path, edit, max: 2400}); await im.decode(); return im; };
      const [im, flat, clear, nohal, ells] = [await load(g.edit), await load({...g.edit, pop: 0, sheen: 0}), await load({...g.edit, mist: 0}), await load({...g.edit, halation: 0}), await load({...g.edit, mask: {...g.edit.mask, subject: 'ellipses'}})];
      const shrink = (src, w, h) => { let cur = src, cw = src.width || src.naturalWidth, ch = src.height || src.naturalHeight; do { cw = Math.max(w, Math.round(cw / 2)); ch = Math.max(h, Math.round(ch / 2)); const k = document.createElement('canvas'); k.width = cw; k.height = ch; const x = k.getContext('2d'); x.imageSmoothingQuality = 'high'; x.drawImage(cur, 0, 0, cw, ch); cur = k; } while (cw > w || ch > h); return cur.getContext('2d').getImageData(0, 0, w, h).data; };
      const cmp = (W, a, b) => { const H = Math.round(W * cv.height / cv.width), p = shrink(a, W, H), q = shrink(b, W, H); let d = 0; const sg = [0, 0, 0]; for (let i = 0; i < p.length; i += 4) for (let k = 0; k < 3; k++) { d += Math.abs(p[i + k] - q[i + k]); sg[k] += (p[i + k] - q[i + k]) / (W * H); } return {diff: d / (W * H * 3), signed: sg.map(v => +v.toFixed(2))}; };
      const base = cmp(96, cv, im);
      window.__sugParity = {...base, process: g.edit.process, pop: g.edit.pop, popped: +cmp(256, cv, im).diff.toFixed(3), unpopped: +cmp(256, cv, flat).diff.toFixed(3), effect: +cmp(256, im, flat).diff.toFixed(3), mist: g.edit.mist, unmisted: +cmp(256, cv, clear).diff.toFixed(3), mistEffect: +cmp(256, im, clear).diff.toFixed(3), halation: g.edit.halation, unhalated: +cmp(256, cv, nohal).diff.toFixed(3), halEffect: +cmp(256, im, nohal).diff.toFixed(3), subject: g.edit.mask?.subject, keepouts: (g.edit.mask?.keepouts ?? []).length, unmatted: +cmp(256, cv, ells).diff.toFixed(3), matteEffect: +cmp(256, im, ells).diff.toFixed(3)};
    })().catch(e => window.__sugParity = {error: String(e)}); return 1"#).await;
    let parity = s.wait_js("window.__sugParity", 30, |v| !v.is_null()).await;
    println!("  suggested edit, gpu vs rust: {parity}");
    let bias = if s.route.platform == siftshot_e2e::Platform::Linux { 1.5 } else { 1.0 };
    let f = |k: &str| parity[k].as_f64().unwrap_or(f64::NAN);
    assert!(
        f("diff") < 2.0
            && parity["signed"].as_array().is_some_and(|v| v.iter().all(|x| x.as_f64().unwrap_or(9.0).abs() < bias))
            && parity["process"].as_u64().is_some_and(|p| p >= 5)
            && f("pop") == 60.0
            && f("mist") == 60.0
            && f("halation") == 60.0,
        "the GPU draws the grading as the Rust renderer does: {parity}"
    );
    assert!(f("effect") > 0.3 && f("popped") < f("unpopped"), "the GPU draws Pop and Sheen as the Rust renderer does: {parity}");
    assert!(f("mistEffect") > 0.3 && f("popped") < f("unmisted"), "the GPU draws Mist as the Rust renderer does: {parity}");
    // Halation only acts around the fixture's brightest areas: when it shows, the GPU draws it too.
    assert!(f("halEffect") < 0.05 || f("popped") < f("unhalated"), "the GPU draws Halation as the Rust renderer does: {parity}");
    // Stream AUTOFACE: the face keep-out the agent sent in the cropped frame is kept in the upright
    // photo, and the lift follows the person matte (SIFTSHOT_TEST_MATTE) on the GPU as in Rust.
    assert!(parity["subject"] == json!("people") && f("keepouts") == 1.0, "keep-outs and the people mode stored: {parity}");
    assert!(f("matteEffect") > 0.3 && f("popped") < f("unmatted"), "the GPU lifts the person matte as the Rust renderer does: {parity}");
    s.shot("07o-suggestion-shown").await;
    // Shift+Y: applied, the crop kept, one undo step.
    s.press("Shift+y").await;
    s.wait_js("document.querySelector('#toast')?.textContent ?? ''", 10, |v| {
        v.as_str().is_some_and(|t| t.contains("Suggested edit applied"))
    })
    .await;
    s.wait_js("!document.querySelector('#develop-suggestion')", 5, TRUE).await;
    let now = saved(s, &a).await;
    assert!((now["exposure"].as_f64().unwrap() - 0.8).abs() < 1e-3 && now["blacks"].as_f64() == Some(-40.0), "{now}");
    assert_eq!((&now["crop"], &now["angle"]), (&before_a["crop"], &before_a["angle"]), "the owner's geometry stays");
    s.press("Mod+z").await;
    s.wait_js("document.querySelector('#toast')?.textContent ?? ''", 10, |v| {
        v.as_str().is_some_and(|t| t.contains("Suggested edit applied"))
    })
    .await;
    s.wait_js("!!document.querySelector('#develop-suggestion')", 10, TRUE).await;
    assert_eq!(saved(s, &a).await["exposure"], before_a["exposure"], "undone");
    s.press("Mod+Shift+z").await;
    s.wait_js("!document.querySelector('#develop-suggestion')", 10, TRUE).await;
    for _ in 0..50 {
        if (saved(s, &a).await["exposure"].as_f64().unwrap_or(0.0) - 0.8).abs() < 1e-3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!((saved(s, &a).await["exposure"].as_f64().unwrap() - 0.8).abs() < 1e-3, "redone");
    // b: Dismiss, then Undo brings it back.
    day_again(s).await;
    let b_tile = photo_tile(s, 4, "sug-b2").await;
    edit_tile(s, &b_tile).await;
    s.wait_js("!!document.querySelector('#develop-suggestion')", 10, TRUE).await;
    s.click("#develop-suggestion-dismiss").await;
    s.wait_js("!document.querySelector('#develop-suggestion')", 5, TRUE).await;
    assert_eq!(
        cli(s, &["suggestions"], &json!(s.route.local(b.as_str().unwrap()).parent().unwrap().to_str().unwrap()))["suggestions"],
        json!([])
    );
    s.press("Mod+z").await;
    s.wait_js("!!document.querySelector('#develop-suggestion')", 10, TRUE).await;
    // Apply all suggestions (b's) from the day's toolbar; Undo takes it back.
    let before_b = saved(s, &b).await;
    day_again(s).await;
    s.wait_js("document.querySelector('#apply-suggestions')?.textContent ?? ''", 10, |v| v.as_str().is_some_and(|t| t.contains("1"))).await;
    s.click("#apply-suggestions").await;
    s.wait_js("document.querySelector('#toast')?.textContent ?? ''", 10, |v| {
        v.as_str().is_some_and(|t| t.contains("1 suggested edit applied"))
    })
    .await;
    s.wait_js("document.querySelectorAll('#main .tile .suggested').length", 5, |v| v.as_u64() == Some(0)).await;
    assert!((saved(s, &b).await["exposure"].as_f64().unwrap() - 0.8).abs() < 1e-3);
    s.press("Mod+z").await;
    s.wait_js("document.querySelectorAll('#main .tile .suggested').length", 10, |v| v.as_u64() == Some(1)).await;
    assert_eq!(saved(s, &b).await["exposure"], before_b["exposure"], "apply all undone");
    // Leave b's suggestion dismissed, for the steps after.
    cli(s, &["dismiss-suggestion"], &b);
}
