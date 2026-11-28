//! Culling (stream E): stacks grouped from the first paint (J3-01), your pick standing for its burst
//! (J3-02), the loupe stepping through every frame (J3-03), brackets apart from bursts (J3-04),
//! reasons in the loupe (J3-07, E-A4), Compare and Survey with before/after (J3-14), stacks made and
//! undone by hand (ADR 0019), suggested rejects in one undo step (J3-05), progress and Day done
//! (J3-11, J3-15), the coverage list (E-A2), matching exposure and white balance (E-A6) and the
//! culling profile in Settings (E-A5).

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
