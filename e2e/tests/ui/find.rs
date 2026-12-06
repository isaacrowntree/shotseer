//! Finding photos later (stream G): the one search box (names, keywords, captions, filters, then
//! what pictures look like), smart collections, and the photo context menu. Runs after `data`,
//! which renamed a day "<date> beach". The AI isn't installed in the UI test: everything here must
//! work without it (J4-02).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, find_by_day_name);
    step!(c, find_reads_filters);
    step!(c, save_search_as_collection);
    step!(c, duplicates_across_card_and_library);
    step!(c, tile_menu);
    step!(c, ctrl_click_after_the_menu);
    step!(c, keywords_are_searchable);
    step!(c, copy_the_picture);
    step!(c, find_a_clip_by_whats_in_it);
    step!(c, drag_a_clip_out);
    step!(c, year_view);
    step!(c, reset_from_the_photo_menu);
}

/// Type into the search box (Ctrl/⌘+F, replace what's there) and search.
pub(super) async fn search_for(s: &Session, text: &str) {
    s.press("Mod+f").await;
    s.wait_js("document.activeElement?.id", 5, |v| v == &json!("search")).await;
    s.press("Mod+a").await;
    for ch in text.chars() {
        s.press(&if ch == ' ' { "Space".to_string() } else { ch.to_string() }).await;
    }
    s.press("Enter").await;
}

/// J4-01, J4-02, J4-11: Ctrl/⌘+F reaches the search box even with the sidebar hidden, and a word of
/// the day's name finds that day's photos without the AI, grouped under the day.
async fn find_by_day_name(c: &mut Ctx) {
    let s = &c.s;
    s.press_on("#main", "F7").await;
    s.wait_js("getComputedStyle(document.querySelector('.sidebar')).display", 5, |v| v == &json!("none")).await;
    search_for(s, "beach").await;
    s.wait_js("getComputedStyle(document.querySelector('.sidebar')).display", 5, |v| v != &json!("none")).await;
    let count = s.wait_js("document.querySelector('#search-count')?.textContent", 20, Value::is_string).await;
    let heads = s.js("return [...document.querySelectorAll('#main .group h2')].map(h => h.textContent)").await;
    assert!(heads.to_string().contains("beach"), "results under the renamed day: {heads} ({count})");
    let tiles = s.js("return document.querySelectorAll('#main .tile').length").await;
    assert!(tiles.as_u64().unwrap() > 0, "photos of the beach day: {count}");
    let scope = s.js("return document.querySelector('#search-scope').textContent").await;
    assert!(scope.as_str().unwrap().contains("day names"), "says what was searched: {scope}");
    assert!(scope.as_str().unwrap().contains("Install the AI"), "offers the AI for what's in photos: {scope}");
    s.shot("20-search").await;
}

/// G-X1: filters and words in one query: "picks beach <year>" reads Picks and the year as filters
/// and finds only the photo picked here, by the day's name. Marks work on search results (R18).
async fn find_reads_filters(c: &mut Ctx) {
    let s = &c.s;
    s.press_on("#main .tile", "p").await;
    s.wait_js("document.querySelector('#main .tile').classList.contains('flag-pick')", 5, TRUE).await;
    let year = c.year.clone();
    search_for(s, &format!("picks beach {year}")).await;
    let chips = s
        .wait_js("[...document.querySelectorAll('#search-chips .chip')].map(c => c.textContent).join('|')", 20, |v| {
            v.as_str().is_some_and(|t| t.contains("Picks"))
        })
        .await;
    assert!(chips.as_str().unwrap().contains(&format!("Shot in {year}")), "the year is a filter: {chips}");
    s.wait_js("document.querySelectorAll('#main .tile').length", 10, |v| v == &json!(1)).await;
    s.shot("21-search-filters").await;
}

/// J4-05/J4-17: a search is saved as a smart collection as it was read; deleting it can be undone.
async fn save_search_as_collection(c: &mut Ctx) {
    let s = &c.s;
    s.click("#search-save").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 5, |v| v.as_str().is_some_and(|t| t.contains("smart collection"))).await;
    s.click("#toast button").await;
    s.wait_js("document.querySelector('#collection-count')?.textContent", 20, |v| v == &json!("1 photo")).await;
    // Reachable from the sidebar too.
    let nav = s.js("return document.querySelector('[data-collections]')?.getAttribute('aria-current')").await;
    assert_eq!(nav, json!("true"), "Collections is current in the sidebar");
    s.click("[data-delete]").await;
    s.wait_js("document.querySelectorAll('.list .row').length", 5, |v| v == &json!(0)).await;
    s.wait_js("document.querySelector('#toast')?.textContent", 5, |v| v.as_str().is_some_and(|t| t.contains("Deleted"))).await;
    s.click("#toast button").await;
    s.wait_js("document.querySelectorAll('.list .row').length", 5, |v| v == &json!(1)).await;
}

/// G-X3: photos imported from the card are on the card and in the library: shown as copies, the
/// library's kept, nothing deleted.
async fn duplicates_across_card_and_library(c: &mut Ctx) {
    let s = &c.s;
    let before = walk_files(&s.run().join("Photos")).len();
    s.click("#open-duplicates").await;
    let n = s.wait_js("document.querySelector('#dupes-count')?.textContent", 60, Value::is_string).await;
    assert!(!n.as_str().unwrap().starts_with("0 "), "copies found: {n}");
    let keep = s.js("return document.querySelector('.group.exact li b')?.textContent").await;
    assert_eq!(keep, json!("Keep (in your library)"), "the library's copy is the one to keep");
    assert_eq!(walk_files(&s.run().join("Photos")).len(), before, "nothing deleted");
    s.shot("23-duplicates").await;
    s.click("[data-collections]").await;
    s.wait_js("document.querySelectorAll('.list .row').length", 10, |v| v == &json!(1)).await;
}

/// M31, J4-07, J4-14: right-click on a photo opens the app's menu (keyboard-operable); "Show in its
/// day" goes to the day the photo was shot in.
async fn tile_menu(c: &mut Ctx) {
    let s = &c.s;
    s.click(".list .row .name").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v == &json!(1)).await;
    s.context_click("#main .tile").await;
    let items = s
        .wait_js("[...document.querySelectorAll('#context-menu [data-menu]')].map(b => b.dataset.menu).join(',')", 5, |v| {
            v.as_str().is_some_and(|t| !t.is_empty())
        })
        .await;
    for want in ["open", "show-day", "similar", "copy-image", "copy-path", "export", "reveal"] {
        assert!(items.as_str().unwrap().split(',').any(|i| i == want), "{want} in the menu: {items}");
    }
    s.shot("22-tile-menu").await;
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#context-menu')", 5, |v| v == &json!(false)).await;
    s.context_click("#main .tile").await;
    s.wait_js("!!document.querySelector('#context-menu')", 5, TRUE).await;
    s.click("[data-menu=show-day]").await;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("beach"))).await;
}

/// D1 after M31: once a right-click has opened the menu, Ctrl/⌘-click still adds a photo to the
/// selection. (WebKitGTK still counts the secondary button as held after its menu, so the next press
/// fires no `pointerdown`: a tile must tell a click's focus from Tab's by `mousedown`.)
async fn ctrl_click_after_the_menu(c: &mut Ctx) {
    let s = &c.s;
    // Its own screen, its tiles drawn, and the menu opened and closed first (the step began on what
    // tile_menu left, before its day's tiles had drawn).
    open_last_day(s).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().is_some_and(|n| n >= 2)).await;
    s.context_click("#main .tile").await;
    s.wait_js("!!document.querySelector('#context-menu')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#context-menu')", 5, |v| v == &json!(false)).await;
    let a = tag(s, "document.querySelectorAll('#main .tile')[0]", "menu-a").await;
    let b = tag(s, "document.querySelectorAll('#main .tile')[1]", "menu-b").await;
    s.click(&a).await;
    s.click_with("Mod", &b).await;
    let sel = "[...document.querySelectorAll('#main .tile')].map((t, i) => t.getAttribute('aria-selected') === 'true' ? i : -1).filter(i => i >= 0)";
    s.wait_js(sel, 5, |v| v == &json!([0, 1])).await;
    s.click(&a).await;
    s.wait_js(sel, 5, |v| v == &json!([0])).await;
}

/// J10-15, J10-04: a keyword added in the keyword sheet is saved with the library and found by the
/// search box. (WebDriver key presses can't type shifted characters, so the Lightroom-style
/// `Places > Bondi` path is proved by `collections::tests` and `keyword_path`.)
async fn keywords_are_searchable(c: &mut Ctx) {
    let s = &c.s;
    s.context_click("#main .tile").await;
    s.wait_js("!!document.querySelector('#context-menu')", 5, TRUE).await;
    s.click("[data-menu=keywords]").await;
    s.wait_js("document.activeElement?.id", 10, |v| v == &json!("keyword-input")).await;
    for k in ["b", "o", "n", "d", "i"] {
        s.press(k).await;
    }
    s.press("Enter").await;
    s.wait_js("document.querySelector('#keywords-have')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("bondi"))).await;
    let saved = std::fs::read_to_string(s.run().join("Photos").join(".shotseer").join("keywords.json")).unwrap_or_default();
    assert!(saved.contains("\"bondi\""), "saved with the library: {saved}");
    s.shot("24-keywords").await;
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#keywords')", 5, |v| v == &json!(false)).await;
    search_for(s, "bondi").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v == &json!(1)).await;
    let why = s.js("return document.querySelector('#main .group .cell')?.title").await;
    assert!(why.as_str().is_some_and(|t| t.contains("keyword")), "says it was found in a keyword: {why}");
    s.click("#main .group h2 button").await;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("beach"))).await;
}

/// J5-03: Copy picture puts the photo, as edited, on the clipboard (from the menu and with Ctrl/⌘+C).
async fn copy_the_picture(c: &mut Ctx) {
    let s = &c.s;
    s.context_click("#main .tile").await;
    s.wait_js("!!document.querySelector('#context-menu')", 5, TRUE).await;
    s.click("[data-menu=copy-image]").await;
    let t = s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("Cop"))).await;
    assert!(t.as_str().unwrap().contains("as a picture"), "copied: {t}");
    // The toast goes away by itself; then the key alone must bring it back.
    s.wait_js("document.querySelector('#toast').hidden", 10, TRUE).await;
    s.press_on("#main .tile", "Mod+c").await;
    let t = s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("Cop"))).await;
    assert!(t.as_str().unwrap().contains("as a picture"), "Ctrl/⌘+C copies the picture: {t}");
}

/// G-X5: a clip is found by what's in it, through the same search box. The clips were indexed in the
/// background after the import (frames every 2 s, a colour-only stand-in for the AI: C2040's red half
/// reads as "sunset"); the result says the moment that matched and the player opens there.
async fn find_a_clip_by_whats_in_it(c: &mut Ctx) {
    let s = &c.s;
    search_for(s, "sunset").await;
    s.wait_js(
        "document.querySelector('#search-count')?.textContent ?? document.querySelector('.empty h2')?.textContent",
        30,
        Value::is_string,
    )
    .await;
    // The search runs again by itself when clips finish indexing (the `clips-indexed` event).
    let chip = s
        .wait_js("document.querySelector('#search-looks .tile .chip.reason')?.textContent ?? ''", 60, |v| {
            v.as_str().is_some_and(|t| t.contains("0:04"))
        })
        .await;
    let keys = s.js("return [...document.querySelectorAll('#search-looks .tile')].map(t => t.dataset.key)").await;
    let keys: Vec<String> = serde_json::from_value(keys).unwrap();
    assert!(keys.len() == 1 && keys[0].ends_with("C2040.MP4"), "only the clip that turns red: {keys:?} ({chip})");
    let scope = s.js("return document.querySelector('#search-scope').textContent").await;
    assert!(scope.as_str().unwrap().contains("clip"), "says clips were searched: {scope}");
    s.shot("24-clip-search").await;
    s.double_click("#search-looks .tile").await;
    s.wait_js("!!document.querySelector('#viewer .player video')", 20, TRUE).await;
    let t =
        s.wait_js("document.querySelector('.player video').currentTime", 20, |v| v.as_f64().is_some_and(|t| (3.9..5.0).contains(&t))).await;
    println!("clip search: C2040 opened at {t} s");
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

/// Stream G2: a clip dragged out of the grid carries its file and its camera XML (the OS drag itself
/// can't be dropped anywhere by a test: under `SHOTSEER_TEST_DRAG` the app writes what it would carry).
async fn drag_a_clip_out(c: &mut Ctx) {
    let s = &c.s;
    let out = s.run().join("dragged.txt");
    let _ = std::fs::remove_file(&out);
    s.drag("#search-looks .tile", (0.5, 0.5), (160.0, 40.0)).await;
    wait_for(10, || out.is_file()).await;
    let got = std::fs::read_to_string(&out).unwrap();
    let names: Vec<&str> = got.lines().map(|l| l.rsplit(['/', '\\']).next().unwrap_or(l)).collect();
    assert_eq!(names, ["C2040.MP4", "C2040M01.XML"], "the clip and its camera XML: {got}");
}

/// J4-13: the library home has year links; a year opens as month sections whose headings open the
/// month. "All years" goes back (the choice is remembered, so it's put back for the steps after).
async fn year_view(c: &mut Ctx) {
    let s = &c.s;
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    let year = c.year.clone();
    s.click(&format!("#library-years [data-year='{year}']")).await;
    let months = s
        .wait_js("[...document.querySelectorAll('#year-view .month-title button')].map(b => b.textContent)", 10, |v| {
            v.as_array().is_some_and(|a| !a.is_empty())
        })
        .await;
    assert!(months.to_string().contains("November"), "the year's months: {months}");
    let cur = s.js(&format!("return document.querySelector(\"#library-years [data-year='{year}']\").getAttribute('aria-current')")).await;
    assert_eq!(cur, json!("true"), "the year link says it's the one shown");
    s.shot("25-year-view").await;
    s.click("#year-view [data-month$='-11']").await;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.starts_with("November")))
        .await;
    s.click("#libraries li:first-child button").await;
    s.click("#library-years .chip:first-child").await;
    s.wait_js("!document.querySelector('#year-view') && document.querySelectorAll('.day-card').length > 0", 10, TRUE).await;
}

/// Reset edit in the photo's right-click menu, in Edit and in the loupe (here with the other photo-menu
/// steps: under WebDriver a right-click leaves WebKitGTK counting the button as held, which earlier areas'
/// pointer drags would trip on): light back to none, one undo step.
/// An earlier step may have edited this photo: the step waits for the panel to show the saved edit, and
/// leaves the photo as it found it.
async fn reset_from_the_photo_menu(c: &mut Ctx) {
    let s = &c.s;
    let path = super::develop::edit_photo(s, 2).await;
    let exposure = format!("(async () => (await window.__TAURI__.core.invoke('get_edit', {{path: {path}}})).exposure)()");
    let was = s.js(&format!("return {exposure}")).await.as_f64().unwrap_or(0.0);
    let slider = "+document.querySelector('#slider-exposure').value";
    s.wait_js(slider, 10, move |v: &Value| v.as_f64().is_some_and(|e| (e - was).abs() < 1e-6)).await;
    let to = if (was - 1.0).abs() < 1e-6 { 1.5 } else { 1.0 };
    let set = |v: f64| {
        format!(
            "const r = document.querySelector('#slider-exposure'); r.value = '{v}'; r.dispatchEvent(new Event('input', {{bubbles: true}})); r.dispatchEvent(new Event('change', {{bubbles: true}})); return 1"
        )
    };
    let is = |want: f64| move |v: &Value| v.as_f64().is_some_and(|e| (e - want).abs() < 1e-6);
    let reset = || async {
        s.wait_js("!!document.querySelector('#context-menu')", 5, TRUE).await;
        s.wait_js("document.querySelector('[data-menu=reset-edit]')?.disabled === false", 5, TRUE).await;
        s.click("[data-menu=reset-edit]").await;
    };
    // Edit: on the GPU's picture.
    s.js(&set(to)).await;
    s.wait_js(&exposure, 10, is(to)).await;
    s.context_click("#viewer-canvas").await;
    reset().await;
    s.wait_js(&exposure, 10, is(0.0)).await;
    s.wait_js(slider, 5, is(0.0)).await;
    s.press("Mod+z").await;
    s.wait_js(&exposure, 10, is(to)).await;
    // The loupe: on the picture, Edit closed.
    s.press("d").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.context_click("#viewer-img").await;
    reset().await;
    s.wait_js(&exposure, 10, is(0.0)).await;
    s.press("Mod+z").await;
    s.wait_js(&exposure, 10, is(to)).await;
    // Left as it was found.
    s.press("d").await;
    s.wait_js(slider, 10, is(to)).await;
    s.js(&set(was)).await;
    s.wait_js(&exposure, 10, is(was)).await;
    // Back to the library for the next area.
    s.press("d").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}
