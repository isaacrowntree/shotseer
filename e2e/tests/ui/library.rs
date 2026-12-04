//! The library: days, Lightroom's mark keys, arrow keys and the loupe.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, library_day);
    step!(c, marks_with_keys);
    step!(c, grid_arrow_keys);
    step!(c, loupe);
}

/// Library: day cards → a day, culled, every burst frame shown (S).
async fn library_day(c: &mut Ctx) {
    let s = &c.s;
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.wait_js("[...document.querySelectorAll('.day-card img')].every(i => i.complete)", 30, TRUE).await;
    s.shot("05-library").await;
    s.click(".day-card:last-of-type").await;
    s.wait_js(ANALYSED, 30, TRUE).await;
    s.press("s").await;
    s.wait_js("document.querySelectorAll('.tile img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) >= 7).await;
    let title = s.js("return document.querySelector('#main .toolbar h1').textContent").await;
    assert!(title.as_str().unwrap().contains("November"), "day title is a readable date: {title}");
}

/// Lightroom's keys on a focused tile: P/U flags, 3 stars, 7 yellow, Mod+Z undoes, 0 clears; Mod+/ lists them.
async fn marks_with_keys(c: &mut Ctx) {
    let s = &c.s;
    let state = s.run().join("Photos").join(".siftshot");
    let saved = |f: &str| std::fs::read_to_string(state.join(f)).unwrap_or_default();
    s.press_on(".tile", "p").await;
    s.wait_js("document.querySelector('.tile').classList.contains('flag-pick')", 5, TRUE).await;
    assert!(saved("flags.json").contains("\"pick\""), "pick saved with the library: {}", saved("flags.json"));
    s.press("u").await;
    s.wait_js("document.querySelector('.tile').classList.contains('flag-pick')", 5, |v| v == &json!(false)).await;
    s.press("3").await;
    s.wait_js("document.querySelector('.tile .badge.stars')?.textContent", 5, |v| v == &json!("★★★")).await;
    s.press("7").await;
    s.wait_js("!!document.querySelector('.tile .badge.label')", 5, TRUE).await;
    wait_for(5, || saved("ratings.json").contains(": 3") && saved("labels.json").contains("Yellow")).await;
    s.press("Mod+z").await;
    s.wait_js("!!document.querySelector('.tile .badge.label')", 5, |v| v == &json!(false)).await;
    wait_for(5, || !saved("labels.json").contains("Yellow")).await;
    s.press("0").await;
    s.wait_js("!!document.querySelector('.tile .badge.stars')", 5, |v| v == &json!(false)).await;
    s.press("Mod+/").await;
    let help = s.wait_js("document.querySelector('#shortcuts')?.textContent", 5, Value::is_string).await;
    assert!(help.as_str().unwrap().contains("Set the star rating") && help.as_str().unwrap().contains("Colour label"), "{help}");
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#shortcuts')", 5, |v| v == &json!(false)).await;
}

/// Arrow keys move focus between shots.
async fn grid_arrow_keys(c: &mut Ctx) {
    let s = &c.s;
    s.press_on(".tile", "ArrowRight").await;
    s.press("ArrowRight").await;
    let idx = s.js("return [...document.querySelectorAll('.tile')].indexOf(document.activeElement)").await;
    assert_eq!(idx, json!(2), "ArrowRight moves focus");
    s.shot("06-day").await;
}

/// Enter opens the loupe on the focused shot: camera details, filmstrip, sidebar; arrows and F6.
async fn loupe(c: &mut Ctx) {
    let s = &c.s;
    s.press("Enter").await;
    let exif =
        s.wait_js("document.querySelector('#viewer-exif')?.textContent", 20, |v| v.as_str().is_some_and(|s| s.contains("ILCE-7M5"))).await;
    println!("viewer exif: {exif}");
    // The full-size preview has replaced the quick one.
    s.wait_js("(() => { const i = document.querySelector('#viewer-img'); return !!i && i.complete && i.naturalWidth > 0 && i.src.endsWith('w=2560'); })()", 20, TRUE).await;
    let covered = s.js("const a = document.querySelector('#viewer-img').getBoundingClientRect(), b = document.querySelector('#viewer-info').getBoundingClientRect(); return a.bottom > b.top + 1").await;
    assert_eq!(covered, json!(false), "viewer image covers the info bar");
    s.shot("07-viewer").await;
    let films = s.js("return [document.querySelectorAll('#filmstrip .film').length, document.querySelectorAll('#main .tile').length, [...document.querySelectorAll('#filmstrip .film')].findIndex(f => f.getAttribute('aria-current') === 'true')]").await;
    assert_eq!(films[0], films[1], "filmstrip holds every shot in the day");
    assert_eq!(films[2], json!(2), "filmstrip highlights the open shot");
    // Stage mode (Safelight): the sidebar glides shut around the loupe; F7 brings it back beside it.
    s.wait_js("getComputedStyle(document.querySelector('.sidebar')).display", 5, |v| v == &json!("none")).await;
    s.press("F7").await;
    let beside = "(() => { const r = document.querySelector('.sidebar').getBoundingClientRect(), v = document.querySelector('#viewer').getBoundingClientRect(); return r.width > 100 && Math.abs(v.left - r.right) < 2; })()";
    s.wait_js(beside, 5, TRUE).await;
    s.press("F7").await;
    s.wait_js("getComputedStyle(document.querySelector('.sidebar')).display", 5, |v| v == &json!("none")).await;
    s.click("#filmstrip .film:first-child").await;
    s.wait_js("document.querySelector('#viewer-title').textContent", 5, |v| v.as_str().is_some_and(|s| s.contains("1 of"))).await;
    s.press("ArrowRight").await;
    s.press("ArrowRight").await;
    s.wait_js("document.querySelector('#viewer-title').textContent", 5, |v| v.as_str().is_some_and(|s| s.contains("3 of"))).await;
    s.press("F6").await;
    s.wait_js("document.querySelector('#filmstrip').hidden", 5, TRUE).await;
    s.press("F6").await;
    s.wait_js(
        "!document.querySelector('#filmstrip').hidden && [...document.querySelectorAll('#filmstrip img')].every(i => i.complete)",
        10,
        TRUE,
    )
    .await;
    s.shot("07a-loupe-filmstrip").await;
}
