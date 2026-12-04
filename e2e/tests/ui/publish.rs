//! Publish to Nexxara (stream PUBLISH, ADR 0021 §3): sign in with a device code approved on the
//! (fake) site, the galleries the user may upload to, publishing the selection with progress,
//! Cancel then Resume with nothing added twice, publishing again finds everything already there,
//! and Open in Nexxara. Nexxara is Siftshot's own fake (`publish::fake`) on loopback: no network,
//! no Local Network prompt, no browser (the address that would open is written to
//! `publish-opened`), no keychain (`SIFTSHOT_TEST_KEYCHAIN`). Stream LIVEPUB: publishing live while
//! a (fake) camera tethers over loopback FTP.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, publish_sign_in);
    step!(c, publish_galleries_and_choices);
    step!(c, publish_cancel_then_resume);
    step!(c, publish_again_adds_nothing);
    step!(c, publish_live_while_tethering); // stream LIVEPUB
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
    open_last_day(s).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.press_on("#main .tile", "Mod+a").await;
    s.wait_js("document.querySelectorAll('#main .tile.selected').length", 5, |v| v.as_u64().unwrap_or(0) > 2).await;
    s.click("#deliver-btn").await; // Safelight: Publish… is in the day's Deliver menu
    s.click("#context-menu [data-menu=publish]").await;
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
    // Safelight: a live gallery's Moment says the numbers once, as stats ("17 sent", "2 already there").
    let said = s
        .wait_js("(() => { const r = document.querySelector('#publish-result'); if (!r) return null; const st = [...r.querySelectorAll('.stat')]; return st.length ? st.map(d => d.querySelector('dd').textContent.trim() + ' ' + d.querySelector('dt').textContent.trim()).join(', ') + '.' : r.textContent; })()", 120, |v| {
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

/// Publishing the same photos again adds nothing: the sheet's plan (stream UICLUB) finds every one in
/// the gallery as it is and sends none; then the sheet closes with no dialog left open.
async fn publish_again_adds_nothing(c: &mut Ctx) {
    let s = &c.s;
    let n = c.nexxara.photos().len();
    let puts = c.nexxara.puts();
    // The live gallery's Moment replaced the form: Send more… brings it back.
    s.click("#publish-send-more").await;
    // The summary before sending: nothing new.
    s.wait_js("document.querySelector('#publish-plan')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.contains("0 new"))).await;
    s.click("#publish-go").await;
    let said = s
        .wait_js("document.querySelector('#publish-nothing')?.textContent", 60, |v| {
            v.as_str().is_some_and(|t| t.starts_with("Nothing to send"))
        })
        .await;
    let text = said.as_str().unwrap();
    let already: usize = text.trim_start_matches("Nothing to send: ").split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
    assert!(already >= n, "every photo is already there: {said}");
    assert_eq!(c.nexxara.photos().len(), n);
    assert_eq!(c.nexxara.puts(), puts, "nothing uploaded again");
    s.click("#publish-close").await;
    s.wait_js("!document.querySelector('#publish')", 5, TRUE).await;
    assert_eq!(s.js("return document.querySelectorAll('dialog[open]').length").await, json!(0));
}

/// Stream LIVEPUB: live publishing while tethering. Switched on from the tether bar for Day 1
/// (picks only, no choice; names not sent: the Publish sheet's choices), two frames from the camera wait for a
/// pick and nothing goes; a pick in the grid sends that frame; while the bar is paused a second pick
/// queues and goes on Resume; nothing is sent twice; switching it off and tethering off leaves no
/// bar, no dialog and no job.
async fn publish_live_while_tethering(c: &mut Ctx) {
    use super::tether::{Camera, NEW_PASSWORD, switch_tethering, tether_state};
    let s = &c.s;
    let n0 = c.nexxara.photos().len();
    switch_tethering(s).await;
    let waiting = tether_state(s, "waiting").await;
    let port: u16 = waiting.rsplit(':').next().unwrap().trim().parse().unwrap();

    s.click("#live-publish").await;
    s.wait_js("document.querySelectorAll('#live-dest option').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    let which = s.js("return document.querySelector('#live-which')?.textContent").await;
    assert!(which.as_str().is_some_and(|t| t.starts_with("Only the frames you pick go")), "{which}");
    assert_eq!(s.js("return document.querySelectorAll('#live-panel input[type=radio]').length").await, json!(0), "picks only: no choice");
    let shares = s.js("return document.querySelector('#live-shares').textContent").await;
    assert!(shares.as_str().unwrap().contains("People's names: not sent"), "{shares}");
    s.shot("21d-publish-live-setup").await;
    s.click("#live-toggle").await;
    s.wait_js("!document.querySelector('#live-panel')", 10, TRUE).await;
    s.wait_js("document.querySelector('#live-publish').textContent", 10, |v| v.as_str().is_some_and(|t| t.starts_with("Live"))).await;

    // Two frames taken now (names and pixels new on every run, so a repeat isn't "already imported").
    // Today at 05:<n0>:10 and :40: two shots, not one burst (a burst is one tile in the grid), and
    // never within a second of another run's frames (a repeat of this step, the tether area's).
    let today = chrono::Local::now().format("%Y:%m:%d").to_string();
    let at = |sec: u32| format!("{today} 05:{:02}:{sec:02}", n0 % 60);
    let dir = s.run().join("e2e-live");
    let (a, b) = (format!("LV{n0}A"), format!("LV{n0}B"));
    let shot = |name: &str, seed: u64, time: &str| {
        siftshot::testkit::photo_in(&dir, name, &siftshot::testkit::picture(seed, 800, 600), &siftshot::testkit::Exif::at(time));
        std::fs::read(dir.join(format!("{name}.JPG"))).unwrap()
    };
    let (ja, jb) = (shot(&a, 300 + n0 as u64, &at(10)), shot(&b, 400 + n0 as u64, &at(40)));
    let mut cam = Camera::connect(port);
    cam.cmd("USER camera");
    // The password the tether area left in Settings.
    assert!(cam.cmd(&format!("PASS {NEW_PASSWORD}")).starts_with("230"));
    assert!(cam.cmd("TYPE I").starts_with("200"));
    cam.stor(&format!("{a}.JPG"), &ja);
    cam.stor(&format!("{b}.JPG"), &jb);
    // The camera has sent its frames and hangs up (the bar shows "waiting" again, then "paused").
    assert!(cam.cmd("QUIT").starts_with("221"));
    tether_state(s, "waiting").await;
    let state = |name: &str| format!("document.querySelector('#live-frames li[data-name=\"{name}.JPG\"]')?.dataset.state");
    s.click("#live-publish").await;
    s.wait_js(&state(&a), 60, |v| v == &json!("waiting")).await;
    s.wait_js(&state(&b), 60, |v| v == &json!("waiting")).await;
    assert_eq!(c.nexxara.photos().len(), n0, "nothing goes before a pick");
    s.shot("21e-publish-live-waiting").await;
    s.click("#live-publish").await;

    // To the frames' day (the batch's "Show"), then P on the first frame: it goes.
    let tile_a = super::cull_tile(&a);
    let shown = s
        .wait_js(
            &format!(
                "({tile_a}) ? 'tile' : (document.querySelector('#toast')?.textContent.includes('new from the camera') ? 'toast' : null)"
            ),
            30,
            Value::is_string,
        )
        .await;
    if shown == json!("toast") {
        s.click("#toast button.btn:not(.ghost)").await;
    }
    s.wait_js(&format!("!!({tile_a})"), 30, TRUE).await;
    // A click selects just this frame (P marks the selection).
    let t = tag(s, &tile_a, &format!("live-a-{n0}")).await; // unique: a repeat's old tile keeps its tag
    s.click(&t).await;
    s.wait_js(&format!("document.querySelector('{t}')?.classList.contains('selected') && document.querySelectorAll('#main .tile.selected').length === 1"), 10, TRUE).await;
    s.press("p").await;
    s.click("#live-publish").await;
    s.wait_js(&state(&a), 60, |v| v == &json!("sent")).await;
    assert_eq!(s.js(&format!("return {}", state(&b))).await, json!("waiting"), "only the pick went");
    let photos = c.nexxara.photos();
    assert_eq!(photos.len(), n0 + 1);
    let sent = photos.last().unwrap();
    assert_eq!(sent.file_name, format!("{a}.JPG"));
    assert!(sent.metadata.get("people").is_none(), "no names unless ticked");
    s.shot("21f-publish-live-sent").await;
    s.click("#live-publish").await;

    // Paused: the second pick queues, nothing goes until Resume, then it goes once.
    s.click("#tether-pause").await;
    tether_state(s, "paused").await;
    let tile_b = super::cull_tile(&b);
    // A click selects just this frame (P marks the selection).
    let t = tag(s, &tile_b, &format!("live-b-{n0}")).await; // unique: a repeat's old tile keeps its tag
    s.click(&t).await;
    s.wait_js(&format!("document.querySelector('{t}')?.classList.contains('selected') && document.querySelectorAll('#main .tile.selected').length === 1"), 10, TRUE).await;
    s.press("p").await;
    s.click("#live-publish").await;
    s.wait_js(&state(&b), 30, |v| v == &json!("queued")).await;
    assert_eq!(c.nexxara.photos().len(), n0 + 1, "paused: nothing goes");
    s.click("#live-publish").await;
    s.click("#tether-resume").await;
    tether_state(s, "waiting").await;
    s.click("#live-publish").await;
    s.wait_js(&state(&b), 60, |v| v == &json!("sent")).await;
    let photos = c.nexxara.photos();
    assert_eq!(photos.len(), n0 + 2, "each pick once");
    let mut hashes: Vec<_> = photos.iter().map(|p| p.content_hash.clone()).collect();
    hashes.sort();
    hashes.dedup();
    assert_eq!(hashes.len(), photos.len(), "nothing twice");

    // Off, then tethering off: no bar, no dialog, nothing left to resume.
    s.click("#live-toggle").await;
    s.wait_js("document.querySelector('#live-publish')?.textContent", 10, |v| v == &json!("Publish live…")).await;
    // The session ends once its queue is done (nothing was left): its last report says so.
    s.wait_js("document.querySelector('#live-publish')?.dataset.session", 30, |v| v == &json!("ended")).await;
    switch_tethering(s).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
    assert_eq!(s.js("return document.querySelectorAll('dialog[open]').length").await, json!(0));
    let jobs = std::fs::read_dir(s.run().join("publish-jobs")).map(|r| r.count()).unwrap_or(0);
    assert_eq!(jobs, 0, "no publish job left behind");
}
