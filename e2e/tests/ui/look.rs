//! Theme, layout and accessibility.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, light_theme_and_layout);
    step!(c, accessibility_report);
}

/// The light theme renders; no sideways scrolling in the panes; no "null" toast.
async fn light_theme_and_layout(c: &mut Ctx) {
    let s = &c.s;
    s.js("document.documentElement.dataset.theme = 'light'; return 1").await;
    s.click("#cards li:first-child button").await;
    let card = s.route.card_label();
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v == &json!(card)).await;
    // The thumbnails on screen have loaded (lazy ones further down load when scrolled to).
    s.wait_js("[...document.querySelectorAll('#main .tile img')].filter(i => i.getBoundingClientRect().top < innerHeight).every(i => i.complete && i.naturalWidth > 0)", 20, TRUE).await;
    s.shot("08-import-light").await;
    let overflow = s.js("return ['.sidebar nav', '.inspector .scroll', '.main'].map(s => document.querySelector(s)).filter(Boolean).filter(e => e.scrollWidth > e.clientWidth + 1).map(e => e.className)").await;
    assert_eq!(overflow, json!([]), "panes scroll sideways");
    let toast = s.js("return document.querySelector('#toast').textContent").await;
    assert!(!toast.as_str().unwrap_or("").contains("null"), "toast shows null: {toast}");
    s.js("document.documentElement.dataset.theme = 'dark'; return 1").await;
}

/// axe-core over the import view (a report for now; Stream F turns it into assertions).
async fn accessibility_report(c: &mut Ctx) {
    let v = c.s.axe("#main").await;
    let n = v.as_array().map_or(0, Vec::len);
    println!("  axe-core: {n} rule(s) violated in #main: {v}");
    assert!(v.is_array(), "axe-core ran: {v}");
}
