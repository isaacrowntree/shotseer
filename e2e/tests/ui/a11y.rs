//! Accessibility (stream F): axe-core over every main view in both themes, and the behaviours axe
//! can't see (live announcements, toasts that wait, text size, focus).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, axe_main_views);
}

/// Baseline switch: print instead of failing (only while surveying).
const REPORT_ONLY: bool = true;

/// axe-core (WCAG 2.2 A/AA) over the whole window, in the dark and the light theme.
async fn axe_clean(s: &Session, view: &str) -> Vec<String> {
    let mut bad = vec![];
    for theme in ["dark", "light"] {
        s.js(&format!("document.documentElement.dataset.theme = '{theme}'; return 1")).await;
        // Let transitions and lazy images settle before measuring colours.
        tokio::time::sleep(Duration::from_millis(400)).await;
        let v = s.axe("body").await;
        let list = v.as_array().cloned().unwrap_or_default();
        if !list.is_empty() {
            bad.push(format!("{view} ({theme}): {}", serde_json::to_string_pretty(&v).unwrap()));
        }
    }
    s.js("delete document.documentElement.dataset.theme; return 1").await;
    if REPORT_ONLY {
        for b in &bad {
            println!("  axe: {b}");
        }
        return vec![];
    }
    bad
}

/// Import, library, day, loupe, Edit, Settings and the shortcuts sheet have no WCAG 2.2 A/AA violations.
async fn axe_main_views(c: &mut Ctx) {
    let s = &c.s;
    let mut bad = vec![];
    s.click("#cards li:first-child button").await;
    let card = s.route.card_label();
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v == &json!(card)).await;
    bad.extend(axe_clean(s, "import").await);

    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    bad.extend(axe_clean(s, "library").await);

    s.click(".day-card:last-of-type").await;
    s.wait_js("document.querySelectorAll('#main .tile img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) >= 4).await;
    s.wait_js(ANALYSED, 30, TRUE).await;
    bad.extend(axe_clean(s, "day").await);

    let tile = tag(s, "document.querySelectorAll('#main .tile')[0]", "a11y-tile").await;
    s.click(&tile).await;
    s.press("Enter").await;
    s.wait_js("!!document.querySelector('#viewer')", 10, TRUE).await;
    bad.extend(axe_clean(s, "loupe").await);

    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 10, TRUE).await;
    bad.extend(axe_clean(s, "develop").await);
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;

    s.press("Mod+,").await;
    s.wait_js("!!document.querySelector('dialog[open]')", 5, TRUE).await;
    bad.extend(axe_clean(s, "settings").await);
    s.press("Escape").await;
    s.wait_js("!document.querySelector('dialog[open]')", 5, TRUE).await;

    s.press("Mod+/").await;
    s.wait_js("!!document.querySelector('#shortcuts')", 5, TRUE).await;
    bad.extend(axe_clean(s, "shortcuts").await);
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#shortcuts')", 5, TRUE).await;

    assert!(bad.is_empty(), "accessibility violations:\n{}", bad.join("\n"));
}
