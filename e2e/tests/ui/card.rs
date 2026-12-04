//! Offloading a card safely (stream SAFE-CARD).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, card_removed_and_reinserted);
    step!(c, second_card_same_slot);
    step!(c, first_card_back);
    step!(c, pull_card);
}

/// The import page of the card in the reader (opened from Devices).
async fn open_card_page(s: &Session) {
    s.wait_js("!!document.querySelector('#cards [data-card]')", 20, TRUE).await;
    s.click("#cards [data-card]").await;
    s.wait_js("!!document.querySelector('#ins-foot')", 10, TRUE).await;
}

/// J2-01, J2-02, J2-03: the card is pulled while its page is up: the page says so, Import goes and
/// no verdict is shown (a pulled card never reads "Safe to format"). Put back, the same card is
/// read again in place and Import returns for what's left.
async fn card_removed_and_reinserted(c: &mut Ctx) {
    open_card_page(&c.s).await;
    let s = &c.s;
    s.wait_js(
        "!!document.querySelector('#import-btn') && !document.querySelector('#import-btn').textContent.startsWith('Checking')",
        30,
        TRUE,
    )
    .await;
    c.s.route.pull_card();
    let s = &c.s;
    let said = s.wait_js("document.querySelector('#card-removed')?.textContent", 15, Value::is_string).await;
    assert_eq!(said, json!("The card was taken out. Insert it again to continue."));
    assert_eq!(s.js("return !!document.querySelector('#import-btn')").await, json!(false), "no Import for a card that's gone");
    assert_eq!(
        s.js("return document.querySelector('#import-verdict')?.textContent ?? null").await,
        Value::Null,
        "no verdict for a pulled card"
    );
    assert_eq!(s.js("return document.querySelector('#verdict-chip')?.textContent ?? null").await, Value::Null, "nor a chip");
    assert_eq!(s.js("return !!document.querySelector('#removed-banner')").await, json!(true));
    s.shot("20-card-removed").await;
    let card = c.s.route.card_src();
    c.s.route.insert_card(&card);
    let s = &c.s;
    // Read again in place: the same page, the same card, Import back.
    s.wait_js("!document.querySelector('#card-removed')", 15, TRUE).await;
    // Card A's page (its photos and clips; later steps put some of its photos in the library, so what's new varies).
    let label = s.route.card_label();
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 30, |v| v == &json!(label)).await;
    s.wait_js("document.querySelector('#main .toolbar .meta')?.textContent", 30, |v| {
        v.as_str().is_some_and(|t| t.starts_with("16 photos and 3 clips · "))
    })
    .await;
    s.wait_js("!!document.querySelector('#import-btn')", 10, TRUE).await;
    let v = s.wait_js("document.querySelector('#import-verdict')?.textContent", 10, Value::is_string).await;
    println!("  card A back: {v}");
}

/// J2-01, J2-04, J2-07, J2-10, J2-12, B2 cancel: card B in the same slot is its own page (never A's
/// verdict); its voice memo and proxy are listed and hold it back until you say you don't need
/// them; progress shows in the sidebar from another view; Cancel asks, then stops after the file;
/// Import returns; Eject is in the window.
async fn second_card_same_slot(c: &mut Ctx) {
    c.s.route.pull_card();
    c.s.wait_js("!!document.querySelector('#card-removed')", 15, TRUE).await;
    let b = c.card_b.clone();
    c.s.route.insert_card(&b);
    let s = &c.s;
    s.wait_js("document.querySelector('#main .toolbar .meta')?.textContent", 30, |v| v == &json!("1 photo · 1 photo new")).await;
    assert_eq!(s.js("return !!document.querySelector('#card-removed')").await, json!(false), "a fresh page for card B");
    let groups = s.js("return [...document.querySelectorAll('#leftovers .left-group')].map(g => g.dataset.group)").await;
    assert_eq!(groups, json!(["audio", "proxy"]), "the voice memo and the proxy are listed");
    let v = s.js("return document.querySelector('#import-verdict').textContent").await;
    assert_eq!(v, json!("Not safe to format: 1 photo not imported yet, 1 audio file and 1 proxy clip left on the card."));
    s.shot("21-card-b").await;

    // Import with a pause per file: leave the page, follow it in the sidebar, come back, cancel.
    let pause = s.run().join("import-pause");
    std::fs::write(&pause, "4000").unwrap();
    s.click("#import-btn").await;
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    let note = s.js("return document.querySelector('#confirm-note')?.textContent").await;
    assert_eq!(note, json!("Stays only on the card: 2 other files."), "the confirm sheet says what stays behind (J2-19)");
    assert_eq!(s.js("return document.activeElement?.value").await, json!("go"), "Import is the default button");
    s.press("Enter").await;
    s.wait_js("!!document.querySelector('#ins-foot .progress')", 10, TRUE).await;
    s.click("#libraries [data-lib=photos]").await;
    let row = s.wait_js("document.querySelector('#sidebar-import')?.textContent", 10, Value::is_string).await;
    assert!(row.as_str().unwrap().contains("Importing"), "{row}");
    s.shot("22-sidebar-progress").await;
    s.click("#sidebar-import button").await;
    s.wait_js("!!document.querySelector('#cancel-import')", 10, TRUE).await;
    s.click("#cancel-import").await;
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.click("#confirm button[value=go]").await;
    let stopping = s.wait_js("document.querySelector('#cancel-import')?.textContent", 5, Value::is_string).await;
    assert_eq!(stopping, json!("Stopping after this file…"));
    std::fs::remove_file(&pause).unwrap();
    let v = s
        .wait_js("document.querySelector('#import-verdict')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.contains("not copied")))
        .await;
    assert!(v.as_str().unwrap().starts_with("Not safe to format: 1 photo not copied"), "{v}");
    // Import is back for the rest (J2-02).
    s.wait_js("document.querySelector('#import-btn')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.starts_with("Import"))).await;
    s.click("#import-btn").await;
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.click("#confirm button[value=go]").await;
    let v = s
        .wait_js("document.querySelector('#import-verdict')?.textContent", 30, |v| {
            v.as_str().is_some_and(|t| t == "Not safe to format: 1 audio file and 1 proxy clip left on the card.")
        })
        .await;
    println!("  card B imported: {v}");
    // The import's Moment is pinned over the page: close it to reach the list of what's left.
    s.click("#import-moment-close").await;
    s.wait_js("!document.querySelector('#import-moment')", 5, TRUE).await;
    // "I don't need these", each group: then it's safe (photos have a backup by default).
    for g in ["audio", "proxy"] {
        let tick = tag(s, &format!("document.querySelector('#leftovers [data-group={g}] input')"), &format!("accept-{g}")).await;
        s.click(&tick).await;
    }
    let v = s
        .wait_js("document.querySelector('#import-verdict')?.textContent", 15, |v| v.as_str().is_some_and(|t| t.starts_with("Safe")))
        .await;
    assert_eq!(v, json!("Safe to format: 2 copies of every photo (library and backup). Files you don't need stay on the card."));
    let last = s.js("return document.querySelector('#sidebar-last-import')?.textContent").await;
    assert!(last.as_str().is_some_and(|t| t.contains("Last import: 1 photo")), "{last}");
    s.shot("23-card-b-safe").await;
    // Eject from the window: a sentence either way (a folder standing in for a card can't be
    // ejected on Linux; the button and its answer are what's tested).
    s.click("#eject-btn").await;
    let said = s.wait_js("document.querySelector('#toast')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.contains("eject"))).await;
    assert!(said.as_str().unwrap().contains(&s.route.card_label()), "{said}");
}

/// J2-01: card A back in the slot card B just left is card A again (its own page, its own verdict).
async fn first_card_back(c: &mut Ctx) {
    c.s.route.pull_card();
    c.s.wait_js("!!document.querySelector('#card-removed')", 15, TRUE).await;
    let a = c.s.route.card_src();
    c.s.route.insert_card(&a);
    let s = &c.s;
    // Card A's page (its photos and clips; later steps put some of its photos in the library, so what's new varies).
    let label = s.route.card_label();
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 30, |v| v == &json!(label)).await;
    s.wait_js("document.querySelector('#main .toolbar .meta')?.textContent", 30, |v| {
        v.as_str().is_some_and(|t| t.starts_with("16 photos and 3 clips · "))
    })
    .await;
    assert_eq!(s.js("return !!document.querySelector('#leftovers')").await, json!(false), "card B's other files aren't card A's");
    let v = s.wait_js("document.querySelector('#import-verdict')?.textContent", 10, Value::is_string).await;
    assert!(!v.as_str().unwrap().contains("audio"), "card A's own verdict, not card B's: {v}");
}

/// Pull the card: the sidebar says so and the library still browses.
async fn pull_card(c: &mut Ctx) {
    c.s.route.pull_card();
    let s = &c.s;
    s.wait_js("document.querySelector('#cards .nav-empty')?.textContent", 15, |v| v.is_string()).await;
    s.click("#libraries li:nth-child(2) button").await;
    s.wait_js("document.querySelectorAll('.day-card img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.shot("09-videos-no-card").await;
}
