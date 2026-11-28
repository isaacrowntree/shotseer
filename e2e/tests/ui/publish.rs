//! Publish to Nexxara (stream PUBLISH, ADR 0021 §3): sign in with a device code approved on the
//! (fake) site, the galleries the user may upload to, publishing the selection with progress,
//! Cancel then Resume with nothing added twice, publishing again finds everything already there,
//! and Open in Nexxara. Nexxara is Siftshot's own fake (`publish::fake`) on loopback: no network,
//! no Local Network prompt, no browser (the address that would open is written to
//! `publish-opened`), no keychain (`SIFTSHOT_TEST_KEYCHAIN`).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, publish_sign_in);
    step!(c, publish_galleries_and_choices);
    step!(c, publish_cancel_then_resume);
    step!(c, publish_again_adds_nothing);
}

fn opened(c: &Ctx) -> String {
    std::fs::read_to_string(c.s.run().join("publish-opened")).unwrap_or_default()
}

/// From the library's last day, everything selected, Publish… opens the sheet; Sign in shows a
/// code and "opens" Nexxara's page; approving it there signs Siftshot in.
async fn publish_sign_in(c: &mut Ctx) {
    let s = &c.s;
    for _ in 0..3 {
        s.press("Escape").await;
    }
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.click(".day-card:last-of-type").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.press_on("#main .tile", "Mod+a").await;
    s.wait_js("document.querySelectorAll('#main .tile.selected').length", 5, |v| v.as_u64().unwrap_or(0) > 2).await;
    s.click("#publish-btn").await;
    s.wait_js("!!document.querySelector('#publish #publish-signin')", 20, TRUE).await;
    s.click("#publish-signin").await;
    let code = s.wait_js("document.querySelector('#publish-code')?.textContent", 20, Value::is_string).await;
    let code = code.as_str().unwrap().to_string();
    assert!(opened(c).ends_with(&format!("/device?code={code}")), "the approval page with the code: {}", opened(c));
    s.shot("21-publish-code").await;
    assert!(c.nexxara.approve(&code, true), "the fake knows code {code}");
    let who = s.wait_js("document.querySelector('#publish-account')?.textContent", 20, Value::is_string).await;
    assert!(who.as_str().unwrap().contains("Test Photographer"), "{who}");
    let secrets = std::fs::read_to_string(c.s.run().join("publish-secrets.json")).unwrap();
    assert!(secrets.contains("nxd_"), "the token is in the (test) keychain");
}

/// The picker lists only the galleries the user may upload to, grouped company › event; the
/// selection is what goes by default; names are off until ticked.
async fn publish_galleries_and_choices(c: &mut Ctx) {
    let s = &c.s;
    let opts = s
        .wait_js(
            "[...document.querySelectorAll('#publish-dest option')].map(o => o.parentElement.label + ' / ' + o.textContent)",
            20,
            |v| v.as_array().is_some_and(|a| !a.is_empty()),
        )
        .await;
    assert_eq!(
        opts,
        json!(["Zack Events › Summer Gala / Day 1 (2026-11-08)", "Zack Events › Summer Gala / Day 2 (protected) (2026-11-09)"])
    );
    assert_eq!(s.js("return document.querySelector('#publish-what-selected').checked").await, json!(true));
    assert_eq!(s.js("return document.querySelector('#publish-share-names').checked").await, json!(false));
    assert_eq!(s.js("return document.querySelector('#publish-share-time').checked").await, json!(true));
    let go = s.js("return document.querySelector('#publish-go').textContent").await;
    assert!(go.as_str().unwrap().starts_with("Publish ") && go.as_str().unwrap().ends_with(" photos"), "{go}");
    s.shot("21a-publish-sheet").await;
}

/// Publishing shows progress; Cancel stops mid-upload with nothing half-added; Resume sends the
/// rest; Open in Nexxara opens the gallery.
async fn publish_cancel_then_resume(c: &mut Ctx) {
    let s = &c.s;
    let total = s.js("return document.querySelectorAll('#main .tile.selected').length").await.as_u64().unwrap() as usize;
    c.nexxara.slow_uploads(Some(Duration::from_millis(300)));
    s.click("#publish-go").await;
    s.wait_js("document.querySelector('#publish-progress')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains(" of "))).await;
    s.shot("21b-publish-progress").await;
    s.click("#publish-cancel").await;
    let said = s
        .wait_js("document.querySelector('#publish-result')?.textContent", 60, |v| v.as_str().is_some_and(|t| t.starts_with("Cancelled")))
        .await;
    println!("publish: {said}");
    let before = c.nexxara.photos().len();
    assert!(before < total, "cancelled before the end ({before} of {total})");
    c.nexxara.slow_uploads(None);
    s.click("#publish-resume-now").await;
    let said = s
        .wait_js("document.querySelector('#publish-result')?.textContent", 120, |v| {
            v.as_str().is_some_and(|t| !t.starts_with("Cancelled") && t.contains(" sent") && !t.contains("not sent yet"))
        })
        .await;
    println!("publish: {said}");
    let photos = c.nexxara.photos();
    // Photos with the same content as another selected one (the library has a few) are stored once
    // and reported as already there: every selected photo is either sent or there, none twice.
    let text = said.as_str().unwrap();
    // "17 sent, 2 already there." → 2 (the tethered copies of a shot have its exact bytes).
    let num = |after: &str| -> usize {
        text.find(after)
            .map(|i| text[..i].chars().rev().take_while(char::is_ascii_digit).collect::<String>().chars().rev().collect::<String>())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    let already = num(" already there");
    let mut names: Vec<&str> = photos.iter().map(|p| p.file_name.as_str()).collect();
    names.sort();
    println!("publish: on Nexxara {names:?}");
    assert_eq!(photos.len() + already, total, "every selected photo sent or already there: {said}");
    let mut hashes: Vec<_> = photos.iter().map(|p| p.content_hash.clone()).collect();
    hashes.sort();
    hashes.dedup();
    assert_eq!(hashes.len(), photos.len(), "no content twice");
    assert!(photos.iter().all(|p| p.metadata["capturedAt"].as_str().is_some_and(|t| t.starts_with("2026-11-08T"))), "capture times went");
    assert!(photos.iter().all(|p| p.metadata.get("people").is_none()), "no names unless ticked");
    s.shot("21c-publish-done").await;
    s.click("#publish-open-gallery").await;
    wait_for(10, || opened(c).ends_with("/events/summer-gala/day-1")).await;
}

/// Publishing the same photos again adds nothing (Nexxara knows them by content), then the sheet
/// closes with no dialog left open.
async fn publish_again_adds_nothing(c: &mut Ctx) {
    let s = &c.s;
    let n = c.nexxara.photos().len();
    let puts = c.nexxara.puts();
    s.click("#publish-go").await;
    let said = s
        .wait_js("document.querySelector('#publish-result')?.textContent", 60, |v| v.as_str().is_some_and(|t| t.starts_with("0 sent")))
        .await;
    let text = said.as_str().unwrap();
    let already: usize = text.trim_start_matches("0 sent, ").split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
    assert!(already >= n && text.contains(" already there") && !text.contains("failed"), "every photo is already there: {said}");
    assert_eq!(c.nexxara.photos().len(), n);
    assert_eq!(c.nexxara.puts(), puts, "nothing uploaded again");
    s.click("#publish-close").await;
    s.wait_js("!document.querySelector('#publish')", 5, TRUE).await;
    assert_eq!(s.js("return document.querySelectorAll('dialog[open]').length").await, json!(0));
}
