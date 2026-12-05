//! Search by phrase and People.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, ai_search);
    step!(c, people_opt_in);
}

/// Local AI: search the (auto-indexed) library by tag. Needs real photos (`cargo xtask e2e <card-dir>`).
async fn ai_search(c: &mut Ctx) {
    let s = &c.s;
    let real_card = s.route.dir.join("real-card").exists();
    if !(real_card && s.js("return await window.__TAURI__.core.invoke('ai_status').then(a => a.available)").await == json!(true)) {
        println!("  (no real card or no AI: skipped)");
        return;
    }
    s.wait_js("!document.querySelector('.sidebar .ai')", 60, TRUE).await; // indexing finished
    s.click("#search").await;
    for ch in "portrait".chars() {
        s.press(&ch.to_string()).await;
    }
    s.press("Enter").await;
    let n = s
        .wait_js("document.querySelector('#main .toolbar .meta')?.textContent", 30, |v| {
            v.as_str().is_some_and(|s| s.contains("tagged") || s.contains("No tag"))
        })
        .await;
    println!("search: {n}");
    assert!(n.as_str().unwrap().contains("tagged portrait"), "search finds portraits: {n}");
    s.wait_js("document.querySelectorAll('#main .tile').length", 10, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.shot("08a-search").await;
}

/// People (ADR 0018) is off until switched on; switching it on asks whether Siftshot is used
/// commercially (No by default: ArcFace, with InsightFace's licence line; Yes: SFace) and records the
/// answer; without an identity model installed the People view says so and offers the components.
async fn people_opt_in(c: &mut Ctx) {
    let s = &c.s;
    s.click("[data-people]").await;
    s.wait_js("!!document.querySelector('#people-off')", 10, TRUE).await;
    s.shot("08b-people-off").await;
    s.click("#people-turn-on").await;
    // "Turn on in Settings…" opens Settings at People, on its switch.
    s.wait_js("document.querySelector('#settings')?.open && !document.querySelector('#settings-panel-people').hidden", 10, TRUE).await;
    s.wait_js("document.activeElement?.id", 5, |v| v == &json!("set-people-on")).await;
    s.click("#set-people-on").await;
    let terms = s.wait_js("document.querySelector('#set-people-terms')?.textContent", 10, Value::is_string).await;
    assert!(terms.as_str().unwrap().contains("non-commercial research use only"), "{terms}");
    assert_eq!(s.js("return document.querySelector('#set-people-no').checked").await, json!(true), "No is the default answer");
    s.click("#set-people-yes").await;
    s.wait_js("!document.querySelector('#set-people-terms')", 5, TRUE).await;
    s.click("#set-people-no").await;
    s.wait_js("!!document.querySelector('#set-people-terms')", 5, TRUE).await;
    s.shot("08c-people-question").await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 5, TRUE).await;
    let file = s.run().join("settings.json");
    let saved = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap_or_default()).unwrap_or_default();
    wait_for(10, || saved()["people"]["enabled"] == json!(true)).await;
    let p = saved()["people"].clone();
    assert_eq!(p["commercial"], json!(false));
    assert!(p["arcface_terms"].as_str().is_some_and(|t| t.starts_with("insightface-models-")), "the accepted terms are recorded: {p}");
    // No identity model in this test's data folder: the view says what's missing and offers the components.
    let st = s.js("return await window.__TAURI__.core.invoke('people_status')").await;
    assert_eq!(st["enabled"], json!(true));
    if st["running"].is_null() {
        let note = s.wait_js("document.querySelector('#people-note')?.textContent", 15, Value::is_string).await;
        assert!(note.as_str().unwrap().contains("Install"), "{note}");
    }
    s.shot("08d-people-on").await;
    // Off again: nothing more is looked at, and the day view has no person filter.
    s.click("#open-settings").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    settings_tab(s, "people").await;
    s.click("#set-people-on").await;
    s.click("#settings button[value=save]").await;
    wait_for(10, || saved()["people"]["enabled"] == json!(false)).await;
    s.wait_js("!document.querySelector('#settings')?.open", 5, TRUE).await; // the sheet is gone before the sidebar is clicked
    open_last_day(s).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    assert_eq!(s.js("return !!document.querySelector('[data-people-filter]')").await, json!(false), "no person filter while People is off");
}
