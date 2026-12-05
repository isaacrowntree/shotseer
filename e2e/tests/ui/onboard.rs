//! Getting started and staying healthy (stream ONBOARD): the guided first run, components, an unreachable library, the couldn't-start screen.

use super::*;

/// The first run, before anything else. `SIFTSHOT_E2E_REPEAT=first_run:<n>` starts the app afresh (no
/// settings, nothing downloaded) before each repeat, so the first run's start-up is what repeats
/// (WebDriver routes).
pub(super) async fn start(c: &mut Ctx) {
    let n = if c.s.wanted("first_run") { siftshot_e2e::repeats("first_run") } else { 0 };
    for i in 0..n {
        if i > 0 {
            let run = c.s.run().to_path_buf();
            c.s.relaunch(|| {
                for f in ["settings.json", "test-autostart"] {
                    let _ = std::fs::remove_file(run.join(f));
                }
                for d in ["components", "Photos", "Backup"] {
                    let _ = std::fs::remove_dir_all(run.join(d));
                }
            })
            .await;
        }
        c.s.begin("first_run");
        first_run(c).await;
        c.s.passed();
    }
}

/// Components, once a card has been imported.
pub(super) async fn components(mut c: &mut Ctx) {
    step!(c, components_health);
}

/// Last: the library's drive goes and comes back; starting fails.
pub(super) async fn recovery(mut c: &mut Ctx) {
    step!(c, library_comes_back);
    step!(c, cant_start_screen);
}

/// stream ONBOARD (J1): the first run is a short guided flow, not the Settings form: Welcome → Library
/// (a Siftshot folder of its own, free space shown) → Backup → Stay ready (open at login, where the
/// icon is) → Optional downloads, picked per row and installed in the background while the window is
/// used. Finishing writes the settings file; the login item is a scratch file under test.
async fn first_run(c: &mut Ctx) {
    let s = &c.s;
    s.wait_js("document.querySelector('#first-run')?.open", 20, TRUE).await;
    // The fade-in done. Stuck at exactly "0" means the animation is still pending, which it stays until
    // the page renders a frame: the timeout's page report (visibility, frames drawn) says why not.
    s.wait_js("getComputedStyle(document.querySelector('#first-run')).opacity", 5, |v| v == &json!("1")).await;
    let welcome = s.js("return document.querySelector('#first-run .body')?.textContent").await;
    let welcome = welcome.as_str().unwrap_or_default();
    assert!(welcome.contains("never deletes or changes anything on the card"), "says it only copies: {welcome}");
    assert!(welcome.contains("Lightroom"), "{welcome}");
    s.shot("01-first-run").await;
    s.click("#fr-next").await;
    // Library: a new Siftshot folder by default, with the free space of its drive.
    s.wait_js("document.querySelector('#first-run')?.dataset.step", 5, |v| v == &json!("library")).await;
    assert_eq!(s.js("return document.querySelector('#fr-lib-new').checked").await, TRUE_V);
    let dest = s.js("return document.querySelector('#first-run .sub .path bdi')?.textContent").await;
    assert_eq!(dest, json!(s.app(&["Photos"])));
    s.wait_js("document.querySelector('#fr-free')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("free"))).await;
    s.shot("01a-first-run-library").await;
    s.click("#fr-next").await;
    // Backup: explained and optional (the test's default fills one in).
    s.wait_js("document.querySelector('#first-run')?.dataset.step", 5, |v| v == &json!("backup")).await;
    let bk = s.js("return document.querySelector('#first-run .path bdi')?.textContent").await;
    assert_eq!(bk, json!(s.app(&["Backup", "Photos"])));
    s.click("#fr-next").await;
    // Stay ready: open at login ticked, and honest about where the icon lives.
    s.wait_js("document.querySelector('#first-run')?.dataset.step", 5, |v| v == &json!("ready")).await;
    assert_eq!(s.js("return document.querySelector('#fr-autostart').checked").await, TRUE_V);
    let hint = s.js("return document.querySelector('#fr-tray-hint')?.textContent").await;
    assert!(hint.as_str().is_some_and(|h| h.contains("icon") && h.contains("Closing the window")), "{hint}");
    s.shot("01b-first-run-ready").await;
    s.click("#fr-next").await;
    // Optional downloads: one row each with its size and what works without it; small ones ticked.
    s.wait_js("document.querySelector('#first-run')?.dataset.step", 5, |v| v == &json!("downloads")).await;
    s.wait_js("document.querySelectorAll('#first-run .dl li').length", 20, |v| v.as_u64() == Some(3)).await;
    let without = s.js("return document.querySelector('#first-run [data-component=test-small]').textContent").await;
    assert!(without.as_str().is_some_and(|t| t.contains("Without it") && t.contains("MB")), "{without}");
    s.shot("01c-first-run-downloads").await;
    // Untick the one that would stall; keep the small and the slow one.
    s.click("#first-run [data-component=test-stall] input").await;
    let label = s.wait_js("document.querySelector('#fr-finish')?.textContent", 5, Value::is_string).await;
    println!("  finish: {label}");
    s.click("#fr-finish").await;
    // The window is free at once: the sheet is gone and the download carries on in the sidebar.
    s.wait_js("!document.querySelector('#first-run')", 5, TRUE).await;
    s.wait_js("!!document.querySelector('#health-download')", 5, TRUE).await;
    assert_eq!(s.js("return !!document.querySelector('dialog[open]')").await, json!(false), "nothing modal while it downloads");
    s.shot("01d-downloading-in-the-background").await;
    let settings_file = s.run().join("settings.json");
    wait_for(10, || settings_file.exists()).await;
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&settings_file).expect("settings saved")).unwrap();
    assert_eq!(saved["photos"]["dest"], json!(s.app(&["Photos"])));
    assert!(s.run().join("test-autostart").exists(), "open at login was asked for (a scratch file under test)");
}

const TRUE_V: Value = Value::Bool(true);

/// The scratch components folder (`SIFTSHOT_COMPONENTS`).
fn components_dir(c: &Ctx) -> PathBuf {
    c.s.run().join("components")
}

/// stream ONBOARD (J12-01/03/11/14, J1-04): the first run's background download finished on its own;
/// a stalled download gives up with a plain sentence and Try again (the raw error behind Details);
/// Cancel stops a download from the sidebar with the sheet closed; Remove takes a component away;
/// offline, one sentence instead of a raw error per row.
async fn components_health(c: &mut Ctx) {
    let s = &c.s;
    let comps = components_dir(c);
    // Downloaded in the background while the card was imported.
    s.wait_js("!document.querySelector('#health-download')", 60, TRUE).await;
    assert!(comps.join("test-small").join("component.json").exists() && comps.join("test-slow").join("component.json").exists());
    // Updates & components (Settings › Updates & components…).
    s.click("#open-settings").await;
    s.wait_js("document.querySelector('#settings')?.open", 5, TRUE).await;
    settings_tab(s, "updates").await;
    s.click("#open-components").await;
    s.wait_js("document.querySelector('#components h1')?.textContent", 10, |v| v == &json!("Updates & components")).await;
    s.wait_js("!!document.querySelector('#components [data-component=test-stall] [data-act=install]')", 20, TRUE).await;
    // A download that stalls gives up after the stall timeout with a sentence and Try again.
    s.click("#components [data-component=test-stall] [data-act=install]").await;
    let p =
        s.wait_js("document.querySelector('#components [data-component=test-stall] .problem')?.textContent", 30, Value::is_string).await;
    assert!(p.as_str().unwrap().starts_with("The download stopped"), "{p}");
    assert!(!p.as_str().unwrap().contains("http"), "no raw error in the sentence: {p}");
    s.wait_js("!!document.querySelector('#components-retry')", 5, TRUE).await;
    s.shot("16-components-stalled").await;
    // Reinstall the slow one, close the sheet: it carries on in the sidebar, and Cancel stops it there.
    s.click("#components [data-component=test-slow] [data-act=reinstall]").await;
    s.wait_js("!!document.querySelector('#components-cancel')", 10, TRUE).await;
    s.click("#components-close").await;
    s.wait_js("!document.querySelector('#components')", 5, TRUE).await;
    s.press("Escape").await; // and Settings: the window is free
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
    s.wait_js("document.querySelector('#health-download')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("Downloading")))
        .await;
    s.click("#health-download .x").await;
    // Stopping a download asks first (Safelight review: the ✕ used to cancel at once).
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.click("#confirm button[value=go]").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("cancelled"))).await;
    s.wait_js("!document.querySelector('#health-download')", 10, TRUE).await;
    assert!(comps.join("test-slow").join("component.json").exists(), "the working copy stays");
    assert!(!comps.join("test-slow.new").exists());
    // Remove: gone from disk, offered again.
    s.click("#open-settings").await;
    s.wait_js("document.querySelector('#settings')?.open", 5, TRUE).await;
    settings_tab(s, "updates").await;
    s.click("#open-components").await;
    s.wait_js("!!document.querySelector('#components [data-component=test-small] [data-act=remove]')", 20, TRUE).await;
    s.click("#components [data-component=test-small] [data-act=remove]").await;
    s.wait_js("!!document.querySelector('#components [data-component=test-small] [data-act=install]')", 20, TRUE).await;
    assert!(!comps.join("test-small").exists());
    // Offline: one sentence for every row, and Try again.
    let far = json!({ "id": "test-far", "title": "Far away", "purpose": "p", "check": format!("{OFFLINE}/far.json") });
    write_feed(&c.feed, &[far]);
    s.click("#components-close").await;
    s.wait_js("!document.querySelector('#components')", 5, TRUE).await;
    s.click("#open-components").await;
    s.wait_js("!!document.querySelector('#components-offline')", 30, TRUE).await;
    // What the row says outside its closed Details disclosure.
    let row = s
        .js("const r = document.querySelector('#components [data-component=test-far]').cloneNode(true); r.querySelectorAll('details').forEach(d => d.remove()); return r.textContent")
        .await;
    assert!(!row.as_str().unwrap().contains("127.0.0.1"), "the address only under Details: {row}");
    assert_eq!(s.js("return !!document.querySelector('#components-retry')").await, TRUE_V, "Try again is offered");
    s.shot("17-components-offline").await;
    write_feed(&c.feed, &feed_rows(&c.site));
    s.click("#components-close").await;
    s.wait_js("!document.querySelector('#components')", 5, TRUE).await;
    s.press("Escape").await; // the Settings sheet underneath
    s.wait_js("!document.querySelector('#settings')", 5, TRUE).await;
}

/// Reload the page as a fresh start would (settings and folders read again from disk).
async fn restart_ui(s: &Session) {
    s.js("location.reload(); return 1").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
}

/// stream ONBOARD (J12-09/10): a library on a drive that's gone says so with Try again and Choose the
/// folder…, and shows its days again by itself when the drive comes back (no click).
async fn library_comes_back(c: &mut Ctx) {
    let s = &c.s;
    let settings_file = s.run().join("settings.json");
    let before = std::fs::read_to_string(&settings_file).unwrap();
    // The photo library moves onto a "drive" folder, which is then unplugged.
    let drive = s.run().join("Drive");
    std::fs::create_dir_all(&drive).unwrap();
    std::fs::rename(s.run().join("Photos"), drive.join("Photos")).unwrap();
    let mut v: Value = serde_json::from_str(&before).unwrap();
    v["photos"]["dest"] = json!(s.app(&["Drive", "Photos"]));
    std::fs::write(&settings_file, v.to_string()).unwrap();
    std::fs::rename(&drive, s.run().join("Drive-away")).unwrap();
    restart_ui(s).await;
    s.wait_js("!!document.querySelector('#libraries [data-lib=photos]')", 20, TRUE).await;
    s.click("#libraries [data-lib=photos]").await;
    let msg = s.wait_js("document.querySelector('#library-unreachable p')?.textContent", 15, Value::is_string).await;
    assert!(msg.as_str().unwrap().contains("isn't reachable"), "{msg}");
    s.wait_js("!!document.querySelector('#library-retry') && !!document.querySelector('#library-locate')", 5, TRUE).await;
    s.shot("18-library-unreachable").await;
    // The drive comes back: its days appear without a click.
    std::fs::rename(s.run().join("Drive-away"), &drive).unwrap();
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    assert_eq!(s.js("return !!document.querySelector('#library-unreachable')").await, json!(false));
    // Put things back.
    std::fs::rename(drive.join("Photos"), s.run().join("Photos")).unwrap();
    std::fs::write(&settings_file, before).unwrap();
}

/// stream ONBOARD (J12-04/05): when Siftshot can't start, the whole window says so (not a 3 s toast),
/// with Report a problem (prefilled, shown first, opened in the browser: never sent by itself) and Try again.
async fn cant_start_screen(c: &mut Ctx) {
    let s = &c.s;
    let flag = s.run().join("fail-boot");
    std::fs::write(&flag, "").unwrap();
    restart_ui(s).await;
    s.wait_js("!!document.querySelector('#boot-error')", 30, TRUE).await;
    let text = s.js("return document.querySelector('#boot-error').textContent").await;
    assert!(text.as_str().unwrap().contains("couldn't start") && text.as_str().unwrap().contains("Try again"), "{text}");
    s.shot("19-cant-start").await;
    s.click("#boot-report").await;
    s.wait_js("document.querySelector('#report')?.open", 10, TRUE).await;
    s.wait_js("document.querySelector('#report-logs')?.value", 10, |v| v.as_str().is_some_and(|t| t.contains("Components"))).await;
    s.click("#report-what").await;
    for ch in " (e2e)".chars() {
        s.press(&ch.to_string()).await;
    }
    s.shot("20-report").await;
    s.click("#report-open").await;
    s.wait_js("!document.querySelector('#report')", 5, TRUE).await;
    let url_file = s.run().join("logs").join("last-report-url");
    wait_for(10, || url_file.exists()).await;
    let url = std::fs::read_to_string(&url_file).unwrap();
    assert!(url.contains("/issues/new?template=bug_report.yml") && url.contains("version=") && url.contains("e2e"), "{url}");
    std::fs::remove_file(&flag).unwrap();
    s.click("#boot-retry").await;
    s.wait_js("!document.querySelector('#boot-error')", 30, TRUE).await;
    s.wait_js("!!document.querySelector('#libraries [data-lib=photos]')", 10, TRUE).await;
}
