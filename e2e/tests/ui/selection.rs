//! Selection, focus and keys (stream A2: D1, D4, R10–R14, M8, M23, M24).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, click_selects_then_p);
    step!(c, shift_click_range_then_p);
    step!(c, select_all_and_none);
    step!(c, pick_sets_never_toggles);
    step!(c, filtered_flagging_keeps_selection);
    step!(c, tab_leaves_the_grid);
    step!(c, loupe_space_and_enter);
    step!(c, lightroom_view_keys);
    step!(c, esc_order_and_single_key_switch);
    step!(c, phone_library_off_until_switched_on);
    step!(c, phone_badge_follows_and_toggles); // stream DESKUI
}

/// R13 (with D1 in docs/plans/ui-decisions.md): a click selects a tile (visibly, as state, not DOM focus)
/// instead of opening it, and P then flags it. On macOS WebKit doesn't focus a clicked button, so today P
/// does nothing there after a click; the step records where focus went.
async fn click_selects_then_p(c: &mut Ctx) {
    let s = &c.s;
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.click(".day-card:last-of-type").await;
    s.wait_js("document.querySelectorAll('#main .tile img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) >= 4).await;
    // The selection steps that follow count and index the day's tiles: they start once its analysis is
    // in, as a burst found later collapses under All and the tiles change under them.
    s.wait_js(ANALYSED, 30, TRUE).await;
    let tile = tag(s, "document.querySelectorAll('#main .tile')[3]", "r13-tile").await;
    // Where does a real click put focus? (Chromium and WebKitGTK: the tile; macOS WebKit: nowhere.)
    s.js("window.__e2eFocus = null; document.addEventListener('mouseup', () => { const a = document.activeElement; window.__e2eFocus = a ? a.tagName + '.' + a.className : null; }, {capture: true, once: true}); return 1").await;
    s.click(&tile).await;
    let focus = s.js("return window.__e2eFocus").await;
    println!("  focus after a real click on a tile: {focus}");
    let open = s.js("return !!document.querySelector('#viewer')").await;
    assert_eq!(open, json!(false), "a click selects; it doesn't open the loupe (D1)");
    let selected = s.js(&format!("const t = document.querySelector('{tile}'); return t.getAttribute('aria-selected') === 'true' || t.classList.contains('selected')")).await;
    assert_eq!(selected, json!(true), "the clicked tile shows as selected");
    s.press("p").await;
    s.wait_js(&format!("document.querySelector('{tile}').classList.contains('flag-pick')"), 3, TRUE).await;
    s.press("u").await;
}

/// The indices of the day's tiles for which `test` (a JS function of a tile) holds.
fn tiles_where(test: &str) -> String {
    format!("[...document.querySelectorAll('#main .tile')].map((t, i) => ({test})(t) ? i : -1).filter(i => i >= 0)")
}

const SELECTED: &str = "t => t.getAttribute('aria-selected') === 'true'";

const PICKED: &str = "t => t.classList.contains('flag-pick')";

/// D1: Shift-click selects a range, Mod-click (Ctrl; ⌘ on the Mac, where Ctrl-click is the context menu)
/// adds one; P flags the whole selection; one Mod+Z takes it all back, redo (⇧⌘Z / Ctrl+Y, M8) puts it
/// back; U clears them all.
async fn shift_click_range_then_p(c: &mut Ctx) {
    let s = &c.s;
    let a = tag(s, "document.querySelectorAll('#main .tile')[0]", "d1-a").await;
    let d = tag(s, "document.querySelectorAll('#main .tile')[3]", "d1-d").await;
    let f = tag(s, "document.querySelectorAll('#main .tile')[5]", "d1-f").await;
    s.click(&a).await;
    s.click_with("Shift", &d).await;
    s.click_with("Mod", &f).await;
    let (sel, picks) = (tiles_where(SELECTED), tiles_where(PICKED));
    s.wait_js(&sel, 3, |v| v == &json!([0, 1, 2, 3, 5])).await;
    assert_eq!(s.js("return !!document.querySelector('#viewer')").await, json!(false), "clicks select; they don't open the loupe");
    s.press("p").await;
    s.wait_js(&picks, 5, |v| v == &json!([0, 1, 2, 3, 5])).await;
    s.shot("17-range-picked").await;
    s.press("Mod+z").await;
    s.wait_js(&picks, 5, |v| v == &json!([])).await;
    s.press(if s.route.platform == siftshot_e2e::Platform::Mac { "Mod+Shift+z" } else { "Ctrl+y" }).await;
    s.wait_js(&picks, 5, |v| v == &json!([0, 1, 2, 3, 5])).await;
    s.press("u").await;
    s.wait_js(&picks, 5, |v| v == &json!([])).await;
}

/// D1 + M24: Mod+A selects every shot shown, Mod+D (Lightroom's Select None) none.
async fn select_all_and_none(c: &mut Ctx) {
    let s = &c.s;
    let n = s.js("return document.querySelectorAll('#main .tile').length").await.as_u64().unwrap();
    s.press_on("#main .tile", "Mod+a").await;
    let sel = tiles_where(SELECTED);
    s.wait_js(&format!("{sel}.length"), 3, |v| v.as_u64() == Some(n)).await;
    s.press("Mod+d").await;
    s.wait_js(&format!("{sel}.length"), 3, |v| v.as_u64() == Some(0)).await;
}

/// J3-05 / J3-08 (Lightroom): P sets the flag, pressing it again keeps it (U clears); X on several photos
/// rejects them all and one Mod+Z restores every one; the toast says what happened and offers Undo.
async fn pick_sets_never_toggles(c: &mut Ctx) {
    let s = &c.s;
    let rejected = tiles_where("t => t.classList.contains('rejected')");
    s.click("#main .tile").await; // (after Select None, a click selects again)
    s.press("p").await;
    s.wait_js("document.querySelector('#main .tile').classList.contains('flag-pick')", 5, TRUE).await;
    s.press("p").await;
    s.press("x").await; // a later key shows that the second P was handled
    s.wait_js(&rejected, 5, |v| v == &json!([0])).await;
    s.press("x").await;
    assert_eq!(s.js(&format!("return {rejected}")).await, json!([0]), "X again keeps the reject");
    s.press("u").await;
    s.wait_js(&rejected, 5, |v| v == &json!([])).await;
    // Several at once: one step to undo.
    s.click_with("Shift", "#main .tile:nth-child(4)").await;
    s.press("x").await;
    s.wait_js(&rejected, 5, |v| v == &json!([0, 1, 2, 3])).await;
    let toast = s
        .wait_js("document.querySelector('#toast')?.textContent", 5, |v| v.as_str().is_some_and(|t| t.contains("Rejected 4 photos")))
        .await;
    assert!(toast.as_str().unwrap().contains("Undo"), "the toast offers Undo: {toast}");
    s.press("Mod+z").await;
    s.wait_js(&rejected, 5, |v| v == &json!([])).await;
}

/// R14: with a filter on, flagging a shot hides it and the selection moves on to the next one, so the
/// next key acts there.
async fn filtered_flagging_keeps_selection(c: &mut Ctx) {
    let s = &c.s;
    let count = "document.querySelectorAll('#main .tile').length";
    // All collapses bursts (the other filters don't): its count is taken with the day's analysis in, or
    // the step ends comparing All with a count from before the bursts were known.
    s.wait_js(ANALYSED, 30, TRUE).await;
    let all = s.js(&format!("return {count}")).await;
    s.click("#main [data-filter=unflagged]").await;
    let n = s.wait_js(count, 5, |v| v.as_u64().unwrap_or(0) > 3).await.as_u64().unwrap();
    s.click("#main .tile").await;
    s.press("p").await;
    s.wait_js(count, 5, |v| v.as_u64() == Some(n - 1)).await;
    s.press("p").await;
    s.wait_js(count, 3, |v| v.as_u64() == Some(n - 2)).await;
    s.wait_js(&tiles_where(SELECTED), 3, |v| v == &json!([0])).await;
    // Under Picks, U takes them back out one after the other.
    s.click("#main [data-filter=picks]").await;
    s.wait_js(count, 5, |v| v.as_u64() == Some(2)).await;
    s.press_on("#main .tile", "u").await;
    s.wait_js(count, 5, |v| v.as_u64() == Some(1)).await;
    s.press("u").await;
    s.wait_js(count, 5, |v| v.as_u64() == Some(0)).await;
    s.click("#main [data-filter=all]").await;
    s.wait_js(count, 5, |v| v == &all).await;
}

/// R12: Tab moves focus on out of the grid (one tab stop: roving tabindex); it never hides the panels.
async fn tab_leaves_the_grid(c: &mut Ctx) {
    let s = &c.s;
    s.press_on("#main .tile", "Tab").await;
    let r = s.js("const a = document.activeElement; return [!!a?.closest?.('.tile'), document.querySelector('.sidebar').getBoundingClientRect().width > 100]").await;
    assert_eq!(r, json!([false, true]), "[focus still on a tile, sidebar shown]");
}

/// R10: in the loupe, focus is inside the viewer and the grid behind it is inert: Enter doesn't reopen
/// the shot the grid had, Space zooms (Lightroom), Tab never reaches the hidden tiles; leaving the loupe
/// puts focus back on the shot it showed.
async fn loupe_space_and_enter(c: &mut Ctx) {
    let s = &c.s;
    let title = "document.querySelector('#viewer-title')?.textContent";
    let fourth = tag(s, "document.querySelectorAll('#main .tile')[3]", "r10-tile").await;
    s.press_on(&fourth, "Enter").await;
    s.wait_js(title, 10, |v| v.as_str().is_some_and(|t| t.contains("4 of"))).await;
    s.press("ArrowRight").await;
    s.wait_js(title, 5, |v| v.as_str().is_some_and(|t| t.contains("5 of"))).await;
    s.press("Enter").await;
    s.press("Space").await;
    s.wait_js("!!document.querySelector('.viewer-stage.zoomed')", 5, TRUE).await;
    let t = s.js(&format!("return {title}")).await;
    assert!(t.as_str().is_some_and(|t| t.contains("5 of")), "Enter in the loupe reopened another shot: {t}");
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#viewer') && !document.querySelector('.viewer-stage.zoomed')", 5, TRUE).await;
    s.press("Tab").await;
    assert_eq!(s.js("return !!document.activeElement?.closest?.('#main')").await, json!(false), "Tab went into the hidden grid");
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let back = s.js("return [...document.querySelectorAll('#main .tile')].indexOf(document.activeElement)").await;
    assert_eq!(back, json!(4), "focus returns to the shot the loupe showed");
}

/// D4: Home/End select the first/last shot; Backspace isn't Back; E opens the loupe, D Edit, D again
/// back to the loupe, E back to the plain loupe, G the grid; F7 hides and shows the sidebar.
async fn lightroom_view_keys(c: &mut Ctx) {
    let s = &c.s;
    let sel = tiles_where(SELECTED);
    let n = s.js("return document.querySelectorAll('#main .tile').length").await.as_u64().unwrap();
    s.press_on("#main .tile", "End").await;
    s.wait_js(&sel, 3, |v| v == &json!([n - 1])).await;
    s.press("Home").await;
    s.wait_js(&sel, 3, |v| v == &json!([0])).await;
    s.press("Backspace").await;
    s.press("e").await;
    s.wait_js("document.querySelector('#viewer-title')?.textContent", 5, |v| v.as_str().is_some_and(|t| t.contains("1 of"))).await;
    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 5, TRUE).await;
    // D again leaves Edit (the owner's choice, ADR 0011 addendum 2026-11-30); E does the same.
    s.press("d").await;
    s.wait_js("!document.querySelector('.develop') && !!document.querySelector('#viewer')", 5, TRUE).await;
    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 5, TRUE).await;
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop') && !!document.querySelector('#viewer')", 5, TRUE).await;
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let sidebar = "document.querySelector('.sidebar').getBoundingClientRect().width > 100";
    s.press("F7").await;
    s.wait_js(sidebar, 3, |v| v == &json!(false)).await;
    s.press("F7").await;
    s.wait_js(sidebar, 3, TRUE).await;
}

/// D4: Esc closes an open dialog before the shortcuts overlay. WCAG 2.1.4: with Settings → "Single-key
/// shortcuts" off, P does nothing and Alt+P (⌥P) flags; switched on again afterwards.
async fn esc_order_and_single_key_switch(c: &mut Ctx) {
    let s = &c.s;
    s.press_on("#main .tile", "Mod+/").await;
    s.wait_js("!!document.querySelector('#shortcuts')", 5, TRUE).await;
    s.press("Mod+,").await;
    s.wait_js("!!document.querySelector('#settings')?.open", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#settings') && !!document.querySelector('#shortcuts')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#shortcuts')", 5, TRUE).await;
    set_single_keys(c, false).await;
    let s = &c.s;
    s.press_on("#main .tile", "p").await;
    assert_eq!(s.js("return document.querySelector('#main .tile').classList.contains('flag-pick')").await, json!(false), "plain P is off");
    s.press("Alt+p").await;
    s.wait_js("document.querySelector('#main .tile').classList.contains('flag-pick')", 5, TRUE).await;
    s.press("Alt+u").await;
    s.wait_js("document.querySelector('#main .tile').classList.contains('flag-pick')", 5, |v| v == &json!(false)).await;
    set_single_keys(c, true).await;
    let s = &c.s;
    s.press_on("#main .tile", "p").await;
    s.wait_js("document.querySelector('#main .tile').classList.contains('flag-pick')", 5, TRUE).await;
    s.press("u").await;
}

/// Stream PHONE (ADR 0024): Settings › Phone is there, off, and offers no pairing while off (the
/// server never starts under test unless switched on, and a test instance never reaches the broker).
async fn phone_library_off_until_switched_on(c: &mut Ctx) {
    let s = &c.s;
    s.press_on("#main .tile", "Mod+,").await;
    s.wait_js("!!document.querySelector('#set-phone-on')", 5, TRUE).await;
    assert_eq!(s.js("return document.querySelector('#set-phone-on').checked").await, json!(false), "off by default");
    assert_eq!(s.js("return !!document.querySelector('#phone-pair')").await, json!(false), "no pairing while off");
    // Stream TUNNEL (ADR 0025 addendum): Automatic (the tunnel, this network as a fallback) is the default way in.
    assert_eq!(s.js("return document.querySelector('#set-phone-reach-auto')?.checked").await, json!(true), "Automatic by default");
    s.click("#settings button[value=cancel]").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
}

/// Stream DESKUI: the window's phone badge says whether the library can be reached and from where, from
/// what the app reports (never the switch alone), and its popover's switch turns it on and off at once.
/// A test instance never reaches the DNS broker, so switched on it's a problem, never "Online"; off, it
/// stops serving and the settings say so.
async fn phone_badge_follows_and_toggles(c: &mut Ctx) {
    let s = &c.s;
    let state = "document.querySelector('.reach')?.dataset.state";
    let file = s.run().join("settings.json");
    let on = || -> Option<bool> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?;
        v["mobile"]["on"].as_bool()
    };
    s.wait_js(state, 5, |v| v == &json!("off")).await;
    assert_eq!(s.js("return document.querySelector('#reach-badge').textContent.trim()").await, json!(""), "off: a quiet icon, no words");
    // Its shortcut opens the popover, focus on the switch.
    s.press_on("#main .tile", "Mod+Shift+l").await;
    s.wait_js("document.activeElement?.id", 5, |v| v == &json!("reach-switch")).await;
    assert_eq!(s.js("return document.querySelector('#reach-switch').dataset.on").await, json!("false"));
    assert_eq!(s.js("return document.querySelector('#reach-phones').textContent").await, json!("0"), "no phone paired");
    s.click("#reach-switch").await;
    wait_for(5, || on() == Some(true)).await;
    let st = s.wait_js(state, 20, |v| v == &json!("problem")).await;
    println!("  switched on, the badge says: {st}");
    let msg = s.wait_js("document.querySelector('#reach-message')?.textContent", 5, Value::is_string).await;
    assert!(msg.as_str().unwrap().contains("DNS broker"), "says why: {msg}");
    assert!(
        s.js("return document.querySelector('#reach-badge').textContent").await.as_str().unwrap().contains("problem"),
        "and says it in words"
    );
    assert_eq!(s.js("return [...document.querySelectorAll('#reach-active li')].length >= 1").await, json!(true), "the internet list");
    s.shot("18b-phone-badge-problem").await;
    // Off from the popover: off at once, the setting too.
    s.click("#reach-switch").await;
    s.wait_js(state, 10, |v| v == &json!("off")).await;
    wait_for(5, || on() == Some(false)).await;
    assert_eq!(s.js("return document.querySelector('#reach-switch').dataset.on").await, json!("false"));
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#reach-pop')", 5, TRUE).await;
}

/// Settings → "Single-key shortcuts" on or off, saved.
async fn set_single_keys(c: &mut Ctx, on: bool) {
    let s = &c.s;
    s.press_on("#main .tile", "Mod+,").await;
    s.wait_js("!!document.querySelector('#settings')?.open", 5, TRUE).await;
    if s.js("return document.querySelector('#set-single-keys').checked").await != json!(on) {
        s.click("#set-single-keys").await;
    }
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
    let file = s.run().join("settings.json");
    let want = format!("\"single_key_shortcuts\": {on}");
    wait_for(5, || std::fs::read_to_string(&file).unwrap_or_default().contains(&want)).await;
}
