//! Culling (stream E): stacks grouped from the first paint (J3-01), your pick standing for its burst
//! (J3-02), the loupe stepping through every frame (J3-03), brackets apart from bursts (J3-04),
//! reasons in the loupe (J3-07, E-A4), Compare and Survey with before/after (J3-14), stacks made and
//! undone by hand (ADR 0019), suggested rejects in one undo step (J3-05), progress and Day done
//! (J3-11, J3-15), the coverage list (E-A2), matching exposure and white balance (E-A6) and the
//! culling profile in Settings (E-A5). Stream E2: the analysis' progress in the toolbar (J3-12),
//! Auto-advance (J3-10), drag-to-pan with the zoom kept through a burst (J3-13), Compare with the
//! effective edit, two cameras lined up from Compare (E-A7), Show latest while tethering and picked
//! clips handed to an editor (J11-02).

use super::*;
use siftshot::testkit::{Exif, burst_frame, photo_in, picture};

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, cull_stacks_from_the_first_paint);
    step!(c, cull_loupe_steps_through_a_burst);
    step!(c, cull_pick_stands_for_its_burst);
    step!(c, cull_bracket_marks_all_frames);
    step!(c, cull_compare_keep_only);
    step!(c, cull_survey_and_flip);
    step!(c, cull_stack_by_hand);
    step!(c, cull_reject_suggested_in_one_step);
    step!(c, cull_progress_and_day_done);
    step!(c, cull_coverage_list);
    step!(c, cull_match_exposure);
    step!(c, cull_profile_in_settings);
    step!(c, cull_auto_advance_toggle);
    step!(c, cull_drag_pans_and_zoom_stays_in_a_burst);
    step!(c, cull_compare_shows_the_edit);
    step!(c, cull_same_moment_lines_up_two_cameras);
    step!(c, cull_show_latest_while_tethering);
    step!(c, cull_picked_clips_for_the_editor);
}

/// The test day: a burst of four (the third out of focus), two single shots, a bracket of three.
const DAY: &str = "15 Bursts";
const TILES_CLOSED: u64 = 4;

fn day_dir(c: &Ctx) -> PathBuf {
    c.s.run().join("Photos").join(&c.year).join(format!("{}-{DAY}", &c.day[..7]))
}

fn make_day(c: &Ctx) -> String {
    let dir = day_dir(c);
    let _ = std::fs::remove_dir_all(&dir);
    let d = &c.day[..10].replace('-', ":");
    let at = |t: &str| Exif::at(&format!("{d} {t}"));
    for (i, (ms, blur)) in [(0, 0.0), (150, 0.0), (300, 6.0), (450, 0.0)].iter().enumerate() {
        photo_in(&dir, &format!("BUR{}", i + 1), &burst_frame(21, 1200, 800, ms / 50, *blur), &at("15:00:00").ms(*ms));
    }
    photo_in(&dir, "ONE1", &picture(31, 1200, 800), &at("15:05:00"));
    photo_in(&dir, "ONE2", &picture(32, 1200, 800), &at("15:10:00"));
    for (i, ev) in [0.0, -2.0, 2.0].iter().enumerate() {
        photo_in(&dir, &format!("BRK{}", i + 1), &burst_frame(41, 1200, 800, i as u32, 0.0), &at("15:20:00").ms(i as u32 * 200).ev(*ev));
    }
    format!("{}/{}", c.year, dir.file_name().unwrap().to_string_lossy())
}

const TILES: &str = "document.querySelectorAll('#main .tile').length";
fn tile(name: &str) -> String {
    format!("[...document.querySelectorAll('#main .tile')].find(e => e.querySelector('.name')?.textContent === {})", json!(name))
}
fn flags(c: &Ctx) -> String {
    std::fs::read_to_string(c.s.run().join("Photos").join(".siftshot").join("flags.json")).unwrap_or_default()
}
fn flag_of(c: &Ctx, name: &str) -> Option<String> {
    let v: Value = serde_json::from_str(&flags(c)).unwrap_or_default();
    v.as_object()?.iter().find(|(k, _)| k.ends_with(&format!("/{name}.ARW"))).and_then(|(_, f)| f.as_str().map(String::from))
}

/// J3-01: the burst and the bracket are one tile each while the day is still being analysed, and the
/// analysis arriving changes nothing (no reflow, nothing unmounted).
async fn cull_stacks_from_the_first_paint(c: &mut Ctx) {
    let s = &c.s;
    for _ in 0..3 {
        s.press("Escape").await;
    }
    let rel = make_day(c);
    let b = json!({ "imported": 18, "days": [rel], "skipped": 0, "errors": [], "segment": null, "paths": [] });
    s.js(&format!("window.__TAURI__.event.emit('tether-batch', {b}); return 1")).await;
    s.wait_js("document.querySelector('#toast button')?.textContent", 10, |v| v == &json!("Show")).await;
    s.click("#toast button").await;
    s.wait_js(TILES, 20, |v| v.as_u64().is_some_and(|n| n > 0)).await;
    let analysing = "document.querySelector('#main .toolbar').textContent.includes('Analysing')";
    s.wait_js(analysing, 5, TRUE).await;
    // J3-12: how far the analysis is, not just "Analysing…".
    let p = s
        .wait_js("document.querySelector('#cull-progress')?.textContent", 20, |v| {
            v.as_str().is_some_and(|t| t.starts_with("Analysing: checking focus") && t.ends_with("of 9"))
        })
        .await;
    println!("  progress: {p}");
    assert_eq!(s.js(&format!("return {TILES}")).await, json!(TILES_CLOSED), "grouped before the analysis replies");
    assert_eq!(s.js(&format!("return {}?.querySelector('.stack')?.textContent", tile("BUR1"))).await, json!("×4"));
    assert_eq!(s.js(&format!("return {}?.querySelector('.stack')?.textContent", tile("BRK1"))).await, json!("Bracket ×3"));
    s.shot("30-stacks-while-analysing").await;
    s.wait_js(ANALYSED, 90, TRUE).await;
    assert_eq!(s.js(&format!("return {TILES}")).await, json!(TILES_CLOSED), "the analysis didn't regroup the grid");
    assert_eq!(s.js(&format!("return !!{}", tile("BUR1"))).await, json!(true), "the tile standing for the burst didn't switch");
}

/// J3-03 + J3-07/E-A4: the loupe opened on a closed burst steps through every frame of it, says
/// where it is, and shows each call with its reason.
async fn cull_loupe_steps_through_a_burst(c: &mut Ctx) {
    let s = &c.s;
    let t = tag(s, &tile("BUR1"), "burst").await;
    s.press_on(&t, "Enter").await;
    s.wait_js("document.querySelector('#viewer-title')?.textContent", 10, |v| {
        v.as_str().is_some_and(|t| t.contains("Burst: frame 1 of 4"))
    })
    .await;
    s.press("ArrowRight").await;
    s.wait_js("document.querySelector('#viewer-title')?.textContent", 10, |v| {
        v.as_str().is_some_and(|t| t.starts_with("BUR2") && t.contains("frame 2 of 4"))
    })
    .await;
    s.press("ArrowRight").await;
    let why = s.wait_js("document.querySelector('#viewer-why')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("Soft"))).await;
    assert!(why.as_str().unwrap().contains("as sharp as the sharpest frame of its burst"), "the reason, with its number: {why}");
    s.shot("31-loupe-burst-reason").await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

/// J3-02: a pick made inside an opened burst stands for it once it's closed, with the burst's marks
/// on the badge.
async fn cull_pick_stands_for_its_burst(c: &mut Ctx) {
    let s = &c.s;
    let t = tag(s, &tile("BUR1"), "burst").await;
    s.press_on(&t, "s").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED + 3)).await;
    let b2 = tag(s, &tile("BUR2"), "bur2").await;
    s.press_on(&b2, "p").await;
    s.wait_js(&format!("document.querySelector('{b2}').classList.contains('flag-pick')"), 5, TRUE).await;
    s.press("s").await; // the focused frame's burst closes
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED)).await;
    let shown = s
        .js(&format!(
            "const t = {}; return t ? [t.classList.contains('flag-pick'), t.querySelector('.stack')?.textContent] : null",
            tile("BUR2")
        ))
        .await;
    assert_eq!(shown, json!([true, "×4 · 1 pick"]), "your pick stands for the burst");
    wait_for(5, || flag_of(c, "BUR2").as_deref() == Some("pick")).await;
}

/// J3-04: X on a closed bracket rejects all its frames, and no bracket frame is called soft.
async fn cull_bracket_marks_all_frames(c: &mut Ctx) {
    let s = &c.s;
    let t = tag(s, &tile("BRK1"), "bracket").await;
    s.press_on(&t, "x").await;
    wait_for(5, || (1..=3).all(|i| flag_of(c, &format!("BRK{i}")).as_deref() == Some("reject"))).await;
    s.press("Mod+z").await;
    wait_for(5, || (1..=3).all(|i| flag_of(c, &format!("BRK{i}")).is_none())).await;
    s.press_on(&t, "s").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED + 2)).await;
    let soft = s.js("return [...document.querySelectorAll('#main .tile')].filter(e => e.querySelector('.name')?.textContent.startsWith('BRK') && e.querySelector('[data-verdict=Soft]')).length").await;
    assert_eq!(soft, json!(0), "a bracket's dark and bright frames aren't soft frames");
    s.press("s").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED)).await;
}

/// J3-14: C on a closed burst compares it (Select and Candidate); → changes the Candidate; Shift+P
/// keeps only the Candidate (it's picked, the others rejected) and one Ctrl/⌘+Z takes it all back.
async fn cull_compare_keep_only(c: &mut Ctx) {
    let s = &c.s;
    let t = tag(s, &tile("BUR2"), "burst").await;
    s.press_on(&t, "c").await;
    s.wait_js("document.querySelectorAll('#compare .pane').length", 10, |v| v == &json!(2)).await;
    let select = s.js("return document.querySelector('#compare .pane[data-role=select]').dataset.key").await;
    assert!(select.as_str().unwrap().contains("BUR2"), "your pick is the Select: {select}");
    let cand = || s.js("return document.querySelector('#compare .pane[data-role=candidate]').dataset.key");
    let first = cand().await;
    s.press("ArrowRight").await;
    s.wait_js("document.querySelector('#compare .pane[data-role=candidate]').dataset.key", 5, |v| v != &first).await;
    let keep = cand().await.as_str().unwrap().rsplit(['/', '\\']).next().unwrap().replace(".ARW", "");
    s.shot("32-compare").await;
    s.press("Shift+p").await;
    wait_for(5, || {
        (1..=4).all(|i| flag_of(c, &format!("BUR{i}")).as_deref() == Some(if format!("BUR{i}") == keep { "pick" } else { "reject" }))
    })
    .await;
    s.press("Mod+z").await;
    wait_for(5, || (1..=4).all(|i| flag_of(c, &format!("BUR{i}")).as_deref() == if i == 2 { Some("pick") } else { None })).await;
}

/// LightCraft's Compare and Survey with before/after: N shows every frame, Delete leaves one out; in
/// Compare, \ flips the Select and the Candidate in one place; Esc steps back out.
async fn cull_survey_and_flip(c: &mut Ctx) {
    let s = &c.s;
    s.press("n").await;
    s.wait_js("document.querySelectorAll('#survey .cell').length", 10, |v| v == &json!(4)).await;
    s.press("Delete").await;
    s.wait_js("document.querySelectorAll('#survey .cell').length", 5, |v| v == &json!(3)).await;
    s.shot("33-survey").await;
    s.press("c").await;
    s.wait_js("document.querySelectorAll('#compare .pane').length", 5, |v| v == &json!(2)).await;
    s.press("\\").await;
    s.wait_js("[...document.querySelectorAll('#compare .pane figcaption b')].map(e => e.textContent)", 5, |v| {
        v == &json!(["Select (before)"])
    })
    .await;
    s.press("\\").await;
    s.wait_js("[...document.querySelectorAll('#compare .pane figcaption b')].map(e => e.textContent)", 5, |v| {
        v == &json!(["Candidate (after)"])
    })
    .await;
    s.press("Escape").await;
    s.wait_js("document.querySelectorAll('#compare .pane').length", 5, |v| v == &json!(2)).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#compare')", 5, TRUE).await;
}

/// ADR 0019: two single shots stacked by hand (Ctrl/⌘+G) become one tile; Ctrl/⌘+Shift+G undoes it,
/// and the stack is kept in the library's records (`stacks.tsv`).
async fn cull_stack_by_hand(c: &mut Ctx) {
    let s = &c.s;
    let one = tag(s, &tile("ONE1"), "one1").await;
    let two = tag(s, &tile("ONE2"), "one2").await;
    s.click(&one).await;
    s.click_with("Mod", &two).await;
    s.press("Mod+g").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED - 1)).await;
    let badge = s.wait_js(&format!("{}?.querySelector('.stack')?.textContent", tile("ONE2")), 10, Value::is_string).await;
    assert_eq!(badge, json!("Stack ×2"), "the focused photo is on top");
    let tsv = std::fs::read_to_string(c.s.run().join("Photos").join(".siftshot").join("stacks.tsv")).unwrap();
    assert!(tsv.lines().filter(|l| l.contains("/ONE1.ARW\t") || l.contains("/ONE2.ARW\t")).count() == 2, "{tsv}");
    let t = tag(s, &tile("ONE2"), "stack").await;
    s.press_on(&t, "Mod+Shift+g").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED)).await;
}

/// J3-05: Suggested rejects has "Reject these N…", which rejects them all as one undo step.
async fn cull_reject_suggested_in_one_step(c: &mut Ctx) {
    let s = &c.s;
    s.click("[data-filter=suggested]").await;
    s.wait_js("document.querySelector('#reject-suggested')?.textContent", 10, |v| {
        v.as_str().is_some_and(|t| t.starts_with("Reject these"))
    })
    .await;
    s.click("#reject-suggested").await;
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.click("#confirm button[value=go]").await;
    wait_for(5, || flag_of(c, "BUR3").as_deref() == Some("reject")).await;
    s.press("Mod+z").await;
    wait_for(5, || flag_of(c, "BUR3").is_none()).await;
    s.click("[data-filter=all]").await;
}

/// J3-11 + J3-15: the toolbar counts every frame left to flag; with all flagged, the day says it's
/// done and where the picks go.
async fn cull_progress_and_day_done(c: &mut Ctx) {
    let s = &c.s;
    // 9 shots, BUR2 picked.
    s.wait_js("document.querySelector('#count-left')?.textContent", 5, |v| v == &json!("8 left")).await;
    s.press("Shift+s").await; // every stack open: every frame selectable
    s.wait_js(TILES, 10, |v| v == &json!(9)).await;
    let t = tag(s, &tile("ONE1"), "one1").await;
    s.click(&t).await;
    s.press("Mod+a").await;
    s.press("x").await;
    s.wait_js("document.querySelector('#day-done')?.textContent", 10, |v| {
        v.as_str().is_some_and(|t| t.contains("Day done") && t.contains("Lightroom"))
    })
    .await;
    s.shot("34-day-done").await;
    s.press("Mod+z").await;
    s.wait_js("document.querySelector('#count-left')?.textContent", 10, |v| v == &json!("8 left")).await;
    s.press("Shift+s").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED)).await;
}

/// E-A2: a coverage list typed for the day; names People doesn't know are said so (this test
/// library has no People), and the list is kept for the day.
async fn cull_coverage_list(c: &mut Ctx) {
    let s = &c.s;
    s.click("#coverage-btn").await;
    s.wait_js("!!document.querySelector('#coverage-names')", 5, TRUE).await;
    s.js("const t = document.querySelector('#coverage-names'); t.value = 'Ann, Zed'; t.dispatchEvent(new Event('input', {bubbles: true})); return 1").await;
    s.click("#coverage-save").await;
    let rows = s
        .wait_js(
            "[...document.querySelectorAll('#coverage-list li')].map(e => e.dataset.status + ' ' + e.querySelector('b').textContent)",
            10,
            |v| v.as_array().is_some_and(|a| a.len() == 2),
        )
        .await;
    assert_eq!(rows, json!(["unknown Ann", "unknown Zed"]));
    let kept: Value =
        serde_json::from_str(&std::fs::read_to_string(c.s.run().join("Photos").join(".siftshot").join("coverage.json")).unwrap()).unwrap();
    assert!(kept.as_object().unwrap().iter().any(|(k, v)| k.ends_with(DAY) && v == &json!(["Ann", "Zed"])), "{kept}");
    s.click("#coverage-btn").await;
}

/// E-A6: two frames selected, Match exposure & WB gives the other one the focused one's exposure
/// and white balance (an edit saved, undoable).
async fn cull_match_exposure(c: &mut Ctx) {
    let s = &c.s;
    let one = tag(s, &tile("ONE2"), "one2").await;
    let two = tag(s, &tile("ONE1"), "one1").await;
    s.click(&one).await;
    s.click_with("Mod", &two).await; // ONE1 focused: the reference
    s.click("#match-look").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| {
        v.as_str().is_some_and(|t| t.contains("Matched exposure and white balance of 1 photo to ONE1"))
    })
    .await;
    let edits = std::fs::read_to_string(c.s.run().join("Photos").join(".siftshot").join("edits.json")).unwrap_or_default();
    assert!(edits.contains("ONE2"), "ONE2 has an edit now: {edits}");
    s.press("Mod+z").await;
    wait_for(10, || {
        !std::fs::read_to_string(c.s.run().join("Photos").join(".siftshot").join("edits.json")).unwrap_or_default().contains("ONE2")
    })
    .await;
}

/// E-A5: Settings shows the culling profile as a file, with Reset, Save and Use from a file.
async fn cull_profile_in_settings(c: &mut Ctx) {
    let s = &c.s;
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    let p = s.wait_js("document.querySelector('#profile')?.textContent", 10, Value::is_string).await;
    assert!(p.as_str().unwrap().contains("taste.json") && p.as_str().unwrap().contains("No account"), "{p}");
    s.click("#profile-reset").await;
    s.wait_js("document.querySelector('#profile')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("Reset: it learns again")))
        .await;
    s.click("#settings button[value=cancel]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
}

/// J3-10: Auto-advance is a visible toggle in the loupe (and the day toolbar): on, a star goes on to
/// the next photo without Caps Lock; off, it stays.
async fn cull_auto_advance_toggle(c: &mut Ctx) {
    let s = &c.s;
    let t = tag(s, &tile("ONE1"), "one1").await;
    s.press_on(&t, "Enter").await;
    let title = "document.querySelector('#viewer-title')?.textContent";
    s.wait_js(title, 10, |v| v.as_str().is_some_and(|t| t.starts_with("ONE1"))).await;
    s.wait_js("document.querySelector('#loupe-advance')?.getAttribute('aria-pressed')", 5, |v| v == &json!("false")).await;
    s.click("#loupe-advance").await;
    s.wait_js("document.querySelector('#loupe-advance').getAttribute('aria-pressed')", 5, |v| v == &json!("true")).await;
    s.press("1").await;
    s.wait_js(title, 10, |v| v.as_str().is_some_and(|t| t.starts_with("ONE2"))).await;
    s.press("Mod+z").await; // ONE1's star
    s.click("#loupe-advance").await;
    s.wait_js("document.querySelector('#loupe-advance').getAttribute('aria-pressed')", 5, |v| v == &json!("false")).await;
    s.press("1").await;
    s.wait_js("document.querySelector('#viewer-marks .stars')?.textContent", 5, |v| v == &json!("★")).await;
    assert!(s.js(&format!("return {title}")).await.as_str().unwrap().starts_with("ONE2"), "off: it stays on the photo");
    s.press("0").await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

/// J3-13: zoomed in, a drag pans (it isn't a click: the zoom stays), and stepping to the next frame
/// of the burst keeps the zoom.
async fn cull_drag_pans_and_zoom_stays_in_a_burst(c: &mut Ctx) {
    let s = &c.s;
    // The closed burst's tile (whichever frame stands for it).
    let t =
        tag(s, "[...document.querySelectorAll('#main .tile')].find(e => e.querySelector('.name')?.textContent.startsWith('BUR'))", "burst")
            .await;
    s.press_on(&t, "s").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED + 3)).await;
    let b1 = tag(s, &tile("BUR1"), "bur1").await;
    s.press_on(&b1, "Enter").await;
    s.wait_js("document.querySelector('#viewer-title')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.starts_with("BUR1"))).await;
    s.click("#viewer-img").await;
    let zoomed = "(() => { const st = document.querySelector('#viewer .viewer-stage'), i = document.querySelector('#viewer-img'); \
                  return st.classList.contains('zoomed') && !st.classList.contains('loading') && i.src.includes('w=8192') && i.complete && i.naturalWidth > 0; })()";
    s.wait_js(zoomed, 20, TRUE).await;
    let at = "(() => { const st = document.querySelector('#viewer .viewer-stage'); return [st.scrollLeft, st.scrollTop, st.scrollWidth - st.clientWidth, st.scrollHeight - st.clientHeight]; })()";
    tokio::time::sleep(Duration::from_millis(300)).await; // the zoom's own scroll lands on the next frame
    let before = s.js(&format!("return {at}")).await;
    println!("  zoomed: {before}");
    let room = before[2].as_f64().unwrap() + before[3].as_f64().unwrap();
    assert!(room > 20.0, "the 100% picture is bigger than the stage: {before}");
    // Drag towards the top left: the view moves to the bottom right.
    // What the drag sends (pointer id and buttons per event): printed, so a failure says what arrived.
    s.js("window.__e2ePan = []; for (const k of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel']) window.addEventListener(k, (e) => window.__e2ePan.push(k + ':' + e.pointerId + ':' + e.buttons), true); return 1").await;
    s.drag("#viewer .viewer-stage", (0.5, 0.5), (-120.0, -120.0)).await;
    println!("  events during the drag: {}", s.js("return window.__e2ePan").await);
    let after = s.wait_js(at, 5, |v| v != &before).await;
    let moved = (after[0].as_f64().unwrap() - before[0].as_f64().unwrap()) + (after[1].as_f64().unwrap() - before[1].as_f64().unwrap());
    assert!(moved > 10.0, "the drag panned: {before} → {after}");
    s.wait_js(zoomed, 2, TRUE).await; // the drag's release wasn't taken as a click (zoom out)
    s.press("ArrowRight").await;
    s.wait_js("document.querySelector('#viewer-title')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.starts_with("BUR2"))).await;
    s.wait_js(zoomed, 20, TRUE).await;
    s.shot("35-zoom-kept-in-burst").await;
    s.press("Escape").await; // zoom out
    s.wait_js("!document.querySelector('#viewer .viewer-stage.zoomed')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let t = tag(s, &tile("BUR1"), "burst").await;
    s.press_on(&t, "s").await;
    s.wait_js(TILES, 10, |v| v == &json!(TILES_CLOSED)).await;
}

/// Stream D2's edit-aware pictures in Compare: a photo with an edit shows it (here, the exposure and
/// white balance matched from another frame).
async fn cull_compare_shows_the_edit(c: &mut Ctx) {
    let s = &c.s;
    let one = tag(s, &tile("ONE2"), "one2").await;
    let two = tag(s, &tile("ONE1"), "one1").await;
    s.click(&one).await;
    s.click_with("Mod", &two).await;
    s.click("#match-look").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("Matched exposure"))).await;
    s.press("c").await;
    s.wait_js("document.querySelectorAll('#compare .pane').length", 10, |v| v == &json!(2)).await;
    let src = s
        .wait_js("[...document.querySelectorAll('#compare .pane')].find(p => p.dataset.key.includes('ONE2'))?.querySelector('img[data-edited]')?.src", 30, Value::is_string)
        .await;
    assert!(src.as_str().unwrap().contains("&e="), "drawn with its edit: {src}");
    let plain = s
        .js("return [...document.querySelectorAll('#compare .pane')].find(p => p.dataset.key.includes('ONE1'))?.querySelector('img').src")
        .await;
    assert!(!plain.as_str().unwrap().contains("&e="), "the unedited one as shot: {plain}");
    s.shot("36-compare-edited").await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#compare')", 5, TRUE).await;
    s.press("Mod+z").await;
    wait_for(10, || {
        !std::fs::read_to_string(c.s.run().join("Photos").join(".siftshot").join("edits.json")).unwrap_or_default().contains("ONE2")
    })
    .await;
}

fn clocks(c: &Ctx) -> Value {
    serde_json::from_str(&std::fs::read_to_string(c.s.run().join("Photos").join(".siftshot").join("clocks.json")).unwrap_or_default())
        .unwrap_or(json!({}))
}

/// E-A7: two frames of the same moment from two cameras (one's clock 1 h 3 min slow) are picked in
/// Compare as "the same moment": that camera's clock is lined up (kept in `clocks.json`), the day
/// reorders, and Undo puts the clock back.
async fn cull_same_moment_lines_up_two_cameras(c: &mut Ctx) {
    let s = &c.s;
    let dir = day_dir(c);
    let d = &c.day[..10].replace('-', ":");
    photo_in(&dir, "KISSA", &picture(51, 1200, 800), &Exif::at(&format!("{d} 15:30:00")).body("ILCE-7M5", "111"));
    photo_in(&dir, "KISSB", &picture(52, 1200, 800), &Exif::at(&format!("{d} 14:26:40")).body("ILCE-7M4", "222"));
    let rel = format!("{}/{}", c.year, dir.file_name().unwrap().to_string_lossy());
    let b = json!({ "imported": 2, "days": [rel], "skipped": 0, "errors": [], "segment": null, "paths": [] });
    s.js(&format!("window.__TAURI__.event.emit('tether-batch', {b}); return 1")).await;
    s.wait_js(&format!("!!{}", tile("KISSB")), 20, TRUE).await;
    let names = "[...document.querySelectorAll('#main .tile .name')].map(e => e.textContent)";
    let order = s.js(&format!("return {names}")).await;
    assert_eq!(order[0], json!("KISSB"), "before: the slow camera's frame comes first: {order}");
    let a = tag(s, &tile("KISSA"), "kissa").await;
    let b = tag(s, &tile("KISSB"), "kissb").await;
    s.click(&a).await;
    s.click_with("Mod", &b).await;
    s.press("c").await;
    s.wait_js("document.querySelectorAll('#compare .pane').length", 10, |v| v == &json!(2)).await;
    s.click("#compare-same-moment").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("same moment now"))).await;
    let o = clocks(c);
    let moved: Vec<f64> = o.as_object().unwrap().values().filter_map(Value::as_f64).filter(|v| *v != 0.0).collect();
    assert_eq!(moved.len(), 1, "one camera's clock moved: {o}");
    assert!((moved[0].abs() - 3_800_000.0).abs() < 1.0, "by 1 h 3 min 20 s: {o}");
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#compare')", 5, TRUE).await;
    // One moment now: the two frames sit together (a burst across cameras).
    let together = format!("[{}, {}].find(t => t)?.querySelector('.stack')?.textContent", tile("KISSA"), tile("KISSB"));
    s.wait_js(&together, 20, |v| v == &json!("×2")).await;
    s.press("Mod+z").await;
    wait_for(10, || clocks(c).as_object().is_some_and(|o| o.values().all(|v| v.as_f64() == Some(0.0)))).await;
    s.wait_js(&format!("{names}[0]"), 20, |v| v == &json!("KISSB")).await;
}

/// Turn tethering on or off in Settings (as the tether area does).
async fn switch_tethering(s: &Session) {
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    s.click("#set-tether").await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    s.wait_js("document.querySelector('#toast').hidden", 10, TRUE).await;
}

/// "Show latest": while tethering, the loupe follows each new frame from the camera.
async fn cull_show_latest_while_tethering(c: &mut Ctx) {
    let s = &c.s;
    switch_tethering(s).await;
    s.wait_js("!!document.querySelector('.tether-bar')", 10, TRUE).await;
    let t = tag(s, &tile("ONE1"), "one1").await;
    s.press_on(&t, "Enter").await;
    let title = "document.querySelector('#viewer-title')?.textContent";
    s.wait_js(title, 10, |v| v.as_str().is_some_and(|t| t.starts_with("ONE1"))).await;
    s.click("#show-latest").await;
    s.wait_js("document.querySelector('#show-latest').getAttribute('aria-pressed')", 5, |v| v == &json!("true")).await;
    let dir = day_dir(c);
    let d = &c.day[..10].replace('-', ":");
    photo_in(&dir, "LATE1", &picture(61, 1200, 800), &Exif::at(&format!("{d} 15:45:00")));
    let rel = format!("{}/{}", c.year, dir.file_name().unwrap().to_string_lossy());
    let b = json!({ "imported": 1, "days": [rel], "skipped": 0, "errors": [], "segment": null, "paths": [] });
    s.js(&format!("window.__TAURI__.event.emit('tether-batch', {b}); return 1")).await;
    s.wait_js(title, 20, |v| v.as_str().is_some_and(|t| t.starts_with("LATE1"))).await;
    s.shot("37-show-latest").await;
    s.click("#show-latest").await;
    s.wait_js("document.querySelector('#show-latest').getAttribute('aria-pressed')", 5, |v| v == &json!("false")).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    switch_tethering(s).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
}

/// J11-02: on the Videos day, the picked clips go to a folder for the editor, with their sidecars.
async fn cull_picked_clips_for_the_editor(c: &mut Ctx) {
    let s = &c.s;
    let clip = walk_files(&s.run().join("Videos"))
        .into_iter()
        .find(|p| p.file_name().is_some_and(|n| n == "C2039.MP4"))
        .expect("C2039.MP4 imported");
    let rel: Vec<String> = clip.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
    s.js(&format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(s.app(&rel)))).await;
    s.wait_js("!!document.querySelector('#viewer .player video')", 20, TRUE).await;
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let t = tag(s, "[...document.querySelectorAll('#main .tile')].find(e => e.dataset.key?.endsWith('C2039.MP4'))", "c2039").await;
    s.press_on(&t, "p").await;
    s.wait_js("document.querySelector('#picked-clips-btn')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("Picked clips 1")))
        .await;
    let out = s.run().join("for-the-editor");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    s.click("#picked-clips-btn").await;
    s.wait_js("!!document.querySelector('#picked-clips-dest')", 5, TRUE).await;
    s.js(&format!(
        "const t = document.querySelector('#picked-clips-dest'); t.value = {}; t.dispatchEvent(new Event('input', {{bubbles: true}})); return 1",
        json!(s.app(&["for-the-editor"]))
    ))
    .await;
    s.shot("38-picked-clips").await;
    s.click("#picked-clips-copy").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("Copied 1 clip"))).await;
    wait_for(10, || out.join("C2039.MP4").is_file()).await;
    assert_eq!(std::fs::metadata(out.join("C2039.MP4")).unwrap().len(), std::fs::metadata(&clip).unwrap().len());
    assert!(clip.is_file(), "the library's clip stays");
    s.press_on(&t, "u").await;
    s.wait_js("document.querySelector('#picked-clips-btn')?.disabled", 10, TRUE).await;
}
