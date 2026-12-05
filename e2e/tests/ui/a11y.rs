//! Accessibility (stream F): axe-core over every main view in both themes, and what axe can't see on one
//! screen: what a screen reader hears (live regions), toasts that wait, the text size, focus moving into
//! the shortcuts sheet and back, every state in a tile's name. The token contrast and the style rules are
//! checked without the app (`app/frontend/scripts/tokens.mjs`, `a11y-check.mjs`, in `cargo xtask check`).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, axe_main_views);
    step!(c, tile_names_carry_every_state);
    step!(c, marks_and_steps_are_announced);
    step!(c, toasts_wait_and_name_their_key);
    step!(c, shortcuts_sheet_takes_and_returns_focus);
    step!(c, text_size_200);
    step!(c, settings_categories);
}

/// Settings' categories, in their sidebar's order (lib/settingsTabs.ts).
const SETTINGS_TABS: [&str; 14] = [
    "general",
    "library",
    "lightroom",
    "develop",
    "watermarks",
    "culling",
    "people",
    "tether",
    "phone",
    "sync",
    "map",
    "storage",
    "updates",
    "advanced",
];

/// Settings as a preferences window: the arrow keys walk its categories (one shown at a time, the tab's
/// panel and nothing else), each without a WCAG 2.2 A/AA violation in either theme (a screenshot of each);
/// the search box keeps only the categories that have the word and Esc empties it before it closes the
/// sheet; the category last shown opens again.
async fn settings_categories(c: &mut Ctx) {
    let s = &c.s;
    settings_at(s, "general").await;
    s.wait_js("document.activeElement?.id", 5, |v| v == &json!("settings-tab-general")).await;
    let mut bad = vec![];
    for (i, tab) in SETTINGS_TABS.iter().enumerate() {
        if i > 0 {
            s.press("ArrowDown").await;
        }
        s.wait_js("document.activeElement?.id", 5, |v| v == &json!(format!("settings-tab-{tab}"))).await;
        let shown = s.js("return [...document.querySelectorAll('#settings [role=tabpanel]')].filter(p => !p.hidden).map(p => p.id)").await;
        assert_eq!(shown, json!([format!("settings-panel-{tab}")]), "one category at a time");
        assert_eq!(
            s.js(&format!("return document.querySelector('#settings-tab-{tab}').getAttribute('aria-selected')")).await,
            json!("true")
        );
        bad.extend(axe_both_themes(s, &format!("settings › {tab}")).await);
        for theme in ["dark", "light"] {
            s.js(&format!("document.documentElement.dataset.theme = '{theme}'; return 1")).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            s.shot(&format!("settings-{tab}-{theme}")).await;
        }
        s.js("delete document.documentElement.dataset.theme; return 1").await;
        if *tab == "tether" {
            // The camera's steps as they show once ticked (never saved: the sheet is closed with Esc).
            s.click("#set-tether").await;
            s.wait_js("!!document.querySelector('#set-tether-password')", 5, TRUE).await;
            bad.extend(axe_both_themes(s, "settings › tether on").await);
            s.shot("settings-tether-on").await;
            s.click("#settings-tab-tether").await;
        }
    }
    s.press("ArrowDown").await; // wraps round
    s.wait_js("document.activeElement?.id", 5, |v| v == &json!("settings-tab-general")).await;
    assert!(bad.is_empty(), "accessibility violations:\n{}", bad.join("\n"));

    // Search: only Map has OpenStreetMap; Esc empties the box first, then closes the sheet.
    s.click("#settings-search").await;
    for ch in "openstreetmap".chars() {
        s.press(&ch.to_string()).await;
    }
    s.wait_js("[...document.querySelectorAll('#settings [role=tab]')].map(t => t.id).join()", 5, |v| v == &json!("settings-tab-map")).await;
    assert_eq!(s.js("return document.querySelector('#settings-panel-map').hidden").await, json!(false), "the one found is shown");
    s.shot("settings-search").await;
    s.press("Escape").await;
    s.wait_js("document.querySelectorAll('#settings [role=tab]').length", 5, |v| v == &json!(SETTINGS_TABS.len())).await;
    assert_eq!(s.js("return !!document.querySelector('#settings')?.open").await, json!(true), "Esc emptied the search, the sheet stays");
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
    // The category last shown (Map) opens again.
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings-panel-map')?.hidden", 5, |v| v == &json!(false)).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
}

/// axe-core (WCAG 2.2 A/AA: contrast, names, roles, nesting, 24 px targets…) over the whole window, in the
/// dark and the light theme; the violations, or none.
pub(super) async fn axe_both_themes(s: &Session, view: &str) -> Vec<String> {
    let mut bad = vec![];
    for theme in ["dark", "light"] {
        s.js(&format!("document.documentElement.dataset.theme = '{theme}'; return 1")).await;
        // Transitions settle before colours are measured.
        tokio::time::sleep(Duration::from_millis(400)).await;
        let v = s.axe("body").await;
        if v.as_array().is_some_and(|l| !l.is_empty()) {
            bad.push(format!("{view} ({theme}): {}", serde_json::to_string_pretty(&v).unwrap()));
        }
    }
    s.js("delete document.documentElement.dataset.theme; return 1").await;
    bad
}

/// Import, library, day, loupe, Edit, Settings and the shortcuts sheet: no WCAG 2.2 A/AA violation in
/// either theme (before stream F: a link inside the date tree's summary, 19 px links, amber text at
/// 1.8:1 in the light theme, a faded toggle on the stage, an unreachable scrolling list).
async fn axe_main_views(c: &mut Ctx) {
    let s = &c.s;
    let mut bad = vec![];
    s.click("#cards li:first-child button").await;
    let card = s.route.card_label();
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v == &json!(card)).await;
    bad.extend(axe_both_themes(s, "import").await);

    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    bad.extend(axe_both_themes(s, "library").await);

    open_day(s).await;
    bad.extend(axe_both_themes(s, "day").await);

    let tile = tag(s, "document.querySelectorAll('#main .tile')[0]", "a11y-tile").await;
    s.click(&tile).await;
    s.press("Enter").await;
    s.wait_js("!!document.querySelector('#viewer')", 10, TRUE).await;
    bad.extend(axe_both_themes(s, "loupe").await);

    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 10, TRUE).await;
    bad.extend(axe_both_themes(s, "develop").await);
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;

    s.press("Mod+,").await;
    s.wait_js("!!document.querySelector('dialog[open]')", 5, TRUE).await;
    bad.extend(axe_both_themes(s, "settings").await);
    s.press("Escape").await;
    s.wait_js("!document.querySelector('dialog[open]')", 5, TRUE).await;

    s.press("Mod+/").await;
    s.wait_js("!!document.querySelector('#shortcuts')", 5, TRUE).await;
    bad.extend(axe_both_themes(s, "shortcuts").await);
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#shortcuts')", 5, TRUE).await;

    assert!(bad.is_empty(), "accessibility violations:\n{}", bad.join("\n"));
}

/// The last day in the library (a deep link to its folder), analysed (its tiles no longer change).
async fn open_day(s: &Session) {
    open_last_day(s).await;
    s.wait_js("document.querySelectorAll('#main .tile img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) >= 4).await;
    s.wait_js(ANALYSED, 30, TRUE).await;
}

/// J13-10: a tile's accessible name (its words, read from its content) has its file name and every state it shows by colour or chip (flag,
/// stars, label); the import's tick is in the name too (no checkbox nested inside a button).
async fn tile_names_carry_every_state(c: &mut Ctx) {
    let s = &c.s;
    open_day(s).await;
    let tile = tag(s, "document.querySelectorAll('#main .tile')[1]", "a11y-name").await;
    s.click(&tile).await;
    s.press("p").await;
    s.press("3").await;
    s.press("7").await;
    let name = s
        .wait_js(&format!("document.querySelector('{tile} .words').textContent"), 5, |v| {
            v.as_str().is_some_and(|n| n.contains("Pick") && n.contains("3 stars") && n.contains("Yellow label"))
        })
        .await;
    let file = s.js(&format!("return document.querySelector('{tile}').title.split(' · ')[0]")).await;
    assert!(name.as_str().unwrap().starts_with(file.as_str().unwrap()), "the name starts with the file's ({file}): {name}");
    s.press("7").await;
    s.press("0").await;
    s.press("u").await;
    s.wait_js(&format!("document.querySelector('{tile} .words').textContent.includes('Pick')"), 5, |v| v == &json!(false)).await;
    // No checkbox (or any control) nested in a tile.
    let nested = s.js("return document.querySelectorAll('.tile [role=checkbox], .tile button, .tile [tabindex]').length").await;
    assert_eq!(nested, json!(0), "controls nested inside a tile");
}

/// J13-02: a screen reader hears marks and loupe steps through the page's live regions, which are always
/// there (an element that appears with its text is often not read).
async fn marks_and_steps_are_announced(c: &mut Ctx) {
    let s = &c.s;
    open_day(s).await;
    let regions = s.js("return ['#sr-polite', '#sr-alert'].map(q => { const e = document.querySelector(q); return !!e && !e.hidden && !!(e.getAttribute('aria-live') || e.getAttribute('role')); })").await;
    assert_eq!(regions, json!([true, true]), "both live regions are in the page");
    let said = "(window.__announced || []).slice(-1)[0] || ''";
    let tile = tag(s, "document.querySelectorAll('#main .tile')[2]", "a11y-say").await;
    s.click(&tile).await;
    s.press("x").await;
    s.wait_js(said, 5, |v| v.as_str().is_some_and(|t| t.contains("Rejected"))).await;
    s.wait_js("document.querySelector('#sr-polite').textContent", 5, |v| v.as_str().is_some_and(|t| t.contains("Rejected"))).await;
    s.press("u").await;
    s.wait_js(said, 5, |v| v.as_str().is_some_and(|t| t.contains("Unflagged"))).await;
    // The loupe says each photo it steps to: "DSC…, 4 of 16, …".
    s.press("Enter").await;
    s.wait_js("!!document.querySelector('#viewer')", 10, TRUE).await;
    s.press("ArrowRight").await;
    let n = s.js("return document.querySelectorAll('#main .tile').length").await;
    s.wait_js(said, 5, |v| v.as_str().is_some_and(|t| t.contains(&format!(" of {n}")))).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

/// Toasts (WCAG 2.2.1): an action whose toast goes by itself has a key, shown on the button and said with
/// the message; a toast stays while the pointer is on it.
async fn toasts_wait_and_name_their_key(c: &mut Ctx) {
    let s = &c.s;
    open_day(s).await;
    let a = tag(s, "document.querySelectorAll('#main .tile')[0]", "a11y-t0").await;
    let b = tag(s, "document.querySelectorAll('#main .tile')[1]", "a11y-t1").await;
    s.click(&a).await;
    s.click_with("Shift", &b).await;
    s.press("x").await;
    s.wait_js("document.querySelector('#toast button kbd')?.textContent", 5, |v| v.as_str().is_some_and(|k| k.contains('Z'))).await;
    // The toast's message, its action and its key are said (after the moment announcements settle).
    s.wait_js("(window.__announced || []).slice(-1)[0] || ''", 5, |v| v.as_str().is_some_and(|t| t.contains("Undo") && t.contains('Z')))
        .await;
    // Held by the pointer past its 10 s.
    s.hover("#toast", (0.2, 0.5)).await;
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(s.js("return document.querySelector('#toast').hidden").await, json!(false), "a hovered toast stays");
    s.hover("#main .toolbar h1", (0.5, 0.5)).await;
    s.wait_js("document.querySelector('#toast').hidden", 6, TRUE).await;
    s.press("Mod+z").await;
    s.wait_js(&format!("document.querySelector('{a}').classList.contains('rejected')"), 5, |v| v == &json!(false)).await;
}

/// J13-09: the shortcuts sheet takes focus when it opens (a screen reader hears it; arrows scroll it) and
/// gives it back when it closes.
async fn shortcuts_sheet_takes_and_returns_focus(c: &mut Ctx) {
    let s = &c.s;
    open_day(s).await;
    let tile = tag(s, "document.querySelectorAll('#main .tile')[0]", "a11y-focus").await;
    s.click(&tile).await;
    s.press_on(&tile, "Mod+/").await;
    s.wait_js("document.activeElement?.closest('#shortcuts') ? document.activeElement.getAttribute('aria-labelledby') : null", 5, |v| {
        v == &json!("shortcuts-title")
    })
    .await;
    s.press("Escape").await;
    s.wait_js(&format!("document.activeElement === document.querySelector('{tile}')"), 5, TRUE).await;
}

/// J13-04 (WCAG 1.4.4): Settings › Text size 200% doubles the text in the whole window; the panes don't
/// scroll sideways and the import's day headings stick under its taller toolbar.
async fn text_size_200(c: &mut Ctx) {
    let s = &c.s;
    set_text_size(s, 200).await;
    s.wait_js("getComputedStyle(document.documentElement).fontSize", 5, |v| v == &json!("32px")).await;
    // A sheet has one scroller, its body (not the dialog around it as well).
    settings_at(s, "library").await;
    s.shot("a11y-settings-200").await;
    let scrolls = s.js("const d = document.querySelector('#settings'); return [d.scrollHeight - d.clientHeight, document.querySelector('#settings .body').scrollHeight > document.querySelector('#settings .body').clientHeight]").await;
    assert!(scrolls[0].as_f64().unwrap() <= 1.0 && scrolls[1] == json!(true), "Settings at 200% scrolls in its body only: {scrolls}");
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    s.click("#cards li:first-child button").await;
    s.wait_js("!!document.querySelector('#main .day-head')", 10, TRUE).await;
    s.shot("a11y-text-200").await;
    let overflow = s.js("return ['.sidebar nav', '.inspector .scroll'].map(q => document.querySelector(q)).filter(Boolean).filter(e => e.scrollWidth > e.clientWidth + 1).map(e => e.className)").await;
    assert_eq!(overflow, json!([]), "panes scroll sideways at 200%");
    let gap = s
        .js("const t = document.querySelector('#main .toolbar').getBoundingClientRect(); const top = parseFloat(getComputedStyle(document.querySelector('#main .day-head')).top); return Math.abs(top - t.height)")
        .await;
    assert!(gap.as_f64().unwrap() <= 1.0, "the day heading sticks right under the toolbar: off by {gap}");
    set_text_size(s, 100).await;
    s.wait_js("getComputedStyle(document.documentElement).fontSize", 5, |v| v == &json!("16px")).await;
}

async fn set_text_size(s: &Session, pct: u32) {
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    s.js(&format!("const e = document.querySelector('#set-text-size'); e.value = '{pct}'; e.dispatchEvent(new Event('change', {{bubbles: true}})); return 1")).await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    s.wait_js("document.querySelector('#toast').hidden", 10, TRUE).await;
}
