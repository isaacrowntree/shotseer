//! The UI test: the real Siftshot app, real input, one session, named steps (see e2e/README.md).
//!
//!     cargo xtask e2e            # Windows (from WSL/Windows) or macOS, whichever this is
//!     cargo xtask e2e --linux    # Linux, in an OrbStack/Docker container
//!
//! Each step is an `async fn(&mut Ctx)` listed in [`ui`]; later streams add steps (their own functions)
//! without editing the same lines. Steps use only [`Session`]: real clicks/keys (`click`, `double_click`,
//! `press`, `press_on`, `drag`, `hover`), page queries (`js`, `wait_js`), screenshots (`shot`) and
//! paths as the app sees them (`s.app(&["Photos"])`), so they run unchanged on every platform.
//! A step that reproduces an open bug runs under `xfail!(c, "R13", step, recover)`.

use serde_json::{Value, json};
use siftshot_e2e::{Session, step};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What steps share besides the session.
struct Ctx {
    s: Session,
    /// The first photo day on the card (`2026-11-08`) and its year.
    day: String,
    year: String,
    /// The old camera dump for Tidy up, and the card's ARWs it was made from.
    old: PathBuf,
    arws: Vec<PathBuf>,
    /// Stream SAFE-CARD: a second card's fixture folder (one photo, a voice memo, a proxy clip).
    card_b: PathBuf,
    /// stream ONBOARD: the local download site the components list comes from, and its feed file.
    site: Site,
    feed: PathBuf,
}

use siftshot::testkit::downloads::{OFFLINE, Serve, Site, write_feed};

/// The test's components (stream ONBOARD): a small one, a slow one (seconds to arrive, so it's still
/// downloading while the window is used) and one that stalls midway.
fn feed_rows(site: &Site) -> Vec<Value> {
    vec![
        site.component("test-small", "Small download", "1", &[("small.bin", vec![1u8; 20_000], Serve::Fast)]),
        site.component(
            "test-slow",
            "Slow download",
            "1",
            &[("slow.bin", vec![2u8; 240_000], Serve::Slow { chunk: 4_000, every: Duration::from_millis(100) })],
        ),
        site.component("test-stall", "Stalling download", "1", &[("stall.bin", vec![3u8; 100_000], Serve::Stall { after: 5_000 })]),
    ]
}

#[tokio::test]
async fn ui() {
    // Two TLS providers are linked in (siftshot's ring, fantoccini's aws-lc-rs): rustls needs one chosen.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let Some(mut route) = siftshot_e2e::prepare() else { return };
    let (old, arws) = old_dump(&route.run, &route.card_src());
    // stream ONBOARD: components come from a local fake site, never the network.
    let site = Site::start();
    let feed = route.run.join("components-feed.json");
    write_feed(&feed, &feed_rows(&site));
    let card_b = second_card(&route.dir, &route.card_src());
    // Insert the fixture card (removed again when the test ends, however it ends).
    route.mount_card();
    // Fresh, isolated state: no settings file → first-run sheet; only the test card is seen.
    let env = [
        ("SIFTSHOT_CONFIG", route.app(&["settings.json"])),
        ("SIFTSHOT_CARD_ROOTS", route.card_root.clone()),
        ("SIFTSHOT_DEFAULT_PHOTOS", route.app(&["Photos"])),
        ("SIFTSHOT_DEFAULT_VIDEOS", route.app(&["Videos"])),
        ("SIFTSHOT_DEFAULT_PHOTOS_BACKUP", route.app(&["Backup", "Photos"])),
        ("SIFTSHOT_DUMP_ROOTS", route.app(&["Old"])),
        // Analysis takes at least this long per photo on a day's first visit: R9's step marks mid-analysis.
        ("SIFTSHOT_TEST_CULL_DELAY_MS", "2500".to_string()),
        // Stream C1: FTP on a loopback port the OS picks, with this login, while the Settings switch is on.
        ("SIFTSHOT_TEST_TETHER", format!("0:camera:{TETHER_PASSWORD}")),
        // stream ONBOARD: the components list from the local site; a stall gives up after 2 s; while
        // `fail-boot` exists, starting fails (the "couldn't start" screen).
        ("SIFTSHOT_TEST_COMPONENTS", route.app(&["components-feed.json"])),
        // Downloads go to a scratch folder on every route (never the user's components).
        ("SIFTSHOT_COMPONENTS", route.app(&["components"])),
        ("SIFTSHOT_TEST_STALL_SECS", "2".to_string()),
        ("SIFTSHOT_TEST_FAIL_BOOT", route.app(&["fail-boot"])),
        // Stream SAFE-CARD: while this file exists, each file an import lands waits its milliseconds.
        ("SIFTSHOT_TEST_IMPORT_PAUSE", route.app(&["import-pause"])),
    ];
    let s = Session::launch(route, &env).await;
    let mut c = Ctx { s, day: String::new(), year: String::new(), old, arws, card_b, site, feed };

    step!(c, first_run);
    step!(c, import_preview);
    step!(c, import_run);
    step!(c, import_again_nothing_new);
    step!(c, components_health);
    step!(c, library_day);
    step!(c, marks_with_keys);
    step!(c, grid_arrow_keys);
    step!(c, loupe);
    step!(c, develop_open);
    step!(c, slider_focus_keeps_shortcuts);
    step!(c, develop_export);
    step!(c, crop_and_straighten);
    step!(c, gpu_matches_export);
    step!(c, zoom_and_back);
    step!(c, deep_link);
    step!(c, video);
    step!(c, video_digits_rate_the_clip);
    step!(c, rate_a_clip);
    step!(c, mark_during_slow_analysis);
    step!(c, picks_filter_counts_flags_only);
    step!(c, next_day_resets_filter);
    step!(c, automatic_verdict_is_not_a_reject);
    step!(c, unreadable_day_is_not_cached);
    step!(c, tether_batch_keeps_scroll_and_marks);
    step!(c, mark_from_month_view);
    step!(c, export_right_after_a_drag);
    step!(c, ai_search);
    step!(c, people_opt_in);
    step!(c, click_selects_then_p);
    step!(c, shift_click_range_then_p);
    step!(c, select_all_and_none);
    step!(c, pick_sets_never_toggles);
    step!(c, filtered_flagging_keeps_selection);
    step!(c, tab_leaves_the_grid);
    step!(c, loupe_space_and_enter);
    step!(c, lightroom_view_keys);
    step!(c, esc_order_and_single_key_switch);
    step!(c, tether_bar);
    step!(c, light_theme_and_layout);
    step!(c, accessibility_report);
    step!(c, rename_day);
    step!(c, rejects_to_trash_and_back);
    step!(c, tidy_up);
    step!(c, card_removed_and_reinserted);
    step!(c, second_card_same_slot);
    step!(c, first_card_back);
    step!(c, pull_card);
    step!(c, library_comes_back);
    step!(c, cant_start_screen);
    c.s.finish().await;
}

// ---------- fixtures ----------

/// An old camera dump for the Tidy-up flow: two shots, one with an .xmp edit.
fn old_dump(run: &Path, card: &Path) -> (PathBuf, Vec<PathBuf>) {
    let old = run.join("Old").join("1001MSDCF");
    std::fs::create_dir_all(old.join("Export")).unwrap();
    let mut arws: Vec<PathBuf> = std::fs::read_dir(card.join("DCIM").join("100MSDCF"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "ARW"))
        .collect();
    arws.sort();
    for a in arws.iter().rev().take(2) {
        // Renamed, and extra bytes make them new to the library (identical content would be a duplicate).
        let mut bytes = std::fs::read(a).unwrap();
        bytes.extend(b"old-dump");
        std::fs::write(old.join(format!("OLD_{}", a.file_name().unwrap().to_string_lossy())), bytes).unwrap();
    }
    std::fs::write(
        old.join(format!("OLD_{}", arws.last().unwrap().with_extension("xmp").file_name().unwrap().to_string_lossy())),
        b"<x:xmpmeta/>",
    )
    .unwrap();
    (old, arws)
}

/// Stream SAFE-CARD: card B, for the same reader slot: one photo the library hasn't seen (a copy of
/// card A's first RAW+JPEG with extra bytes), a voice memo and a Sony proxy clip, which Siftshot
/// doesn't import and the format verdict must count.
fn second_card(dir: &Path, card_a: &Path) -> PathBuf {
    let b = dir.join("card-b");
    let _ = std::fs::remove_dir_all(&b);
    let dcim = b.join("DCIM").join("100MSDCF");
    std::fs::create_dir_all(&dcim).unwrap();
    std::fs::create_dir_all(b.join("PRIVATE").join("M4ROOT").join("SUB")).unwrap();
    for ext in ["ARW", "JPG"] {
        let mut bytes = std::fs::read(card_a.join("DCIM").join("100MSDCF").join(format!("DSC09810.{ext}"))).unwrap();
        bytes.extend(b"card-b");
        std::fs::write(dcim.join(format!("DSC09900.{ext}")), bytes).unwrap();
    }
    std::fs::write(dcim.join("DSC09900.WAV"), vec![0u8; 48_000]).unwrap();
    std::fs::write(b.join("PRIVATE").join("M4ROOT").join("SUB").join("C0001S03.MP4"), vec![1u8; 64_000]).unwrap();
    b
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk_files(&p)) } else { out.push(p) }
        }
    }
    out
}

fn count_files(root: &Path) -> usize {
    walk_files(root).iter().filter(|p| !p.strip_prefix(root).unwrap().components().any(|c| c.as_os_str() == ".siftshot")).count()
}

/// Poll a condition on disk until it holds.
async fn wait_for(secs: u64, ok: impl Fn() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out waiting for a condition");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Give the element `expr` finds a selector (`[data-e2e=name]`), for real clicks on things CSS can't name.
async fn tag(s: &Session, expr: &str, name: &str) -> String {
    let ok = s.js(&format!("const e = ({expr}); if (!e) return false; e.dataset.e2e = {}; return true", json!(name))).await;
    assert_eq!(ok, json!(true), "nothing for {name}: {expr}");
    format!("[data-e2e=\"{name}\"]")
}

const TRUE: fn(&Value) -> bool = |v| v == &json!(true);

/// Records the player's media events (time, event, currentTime, readyState, networkState, paused), so
/// a clip that doesn't play can say why ([`PLAYER_STATE`]).
const PLAYER_LOG: &str = r#"
const v = document.querySelector('.player video'), t0 = performance.now();
window.__vlog = [];
for (const e of ['loadstart','loadedmetadata','loadeddata','canplay','play','playing','pause','waiting','stalled','seeking','seeked','error','emptied','abort','ended'])
  v.addEventListener(e, () => window.__vlog.push([Math.round(performance.now() - t0), e, v.currentTime, v.readyState, v.networkState, v.paused]));
return 1"#;

/// The player's state for a failure message: source, position, buffered ranges, error, event log.
const PLAYER_STATE: &str = r#"
const v = document.querySelector('.player video');
const b = []; for (let i = 0; i < v.buffered.length; i++) b.push([v.buffered.start(i), v.buffered.end(i)]);
return { src: v.currentSrc.replace(/t=[0-9a-f]+/, 't=…'), currentTime: v.currentTime, duration: v.duration, paused: v.paused,
  readyState: v.readyState, networkState: v.networkState, error: v.error && [v.error.code, v.error.message], buffered: b,
  shown: document.querySelector('.player .err')?.textContent ?? null, events: window.__vlog }"#;

/// Wait until the clip has played past `secs`; on timeout, fail with the player's state.
async fn played_past(s: &Session, clip: &str, secs: f64, timeout: u64) -> f64 {
    let start = Instant::now();
    loop {
        let t = s.js("return document.querySelector('.player video').currentTime").await.as_f64().unwrap_or(0.0);
        if t > secs {
            return t;
        }
        if start.elapsed() > Duration::from_secs(timeout) {
            let state = s.js(PLAYER_STATE).await;
            panic!("{clip} never played past {secs} s (at {t}): {state:#}");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

// ---------- steps ----------

/// stream ONBOARD (J1): the first run is a short guided flow, not the Settings form: Welcome → Library
/// (a Siftshot folder of its own, free space shown) → Backup → Stay ready (open at login, where the
/// icon is) → Optional downloads, picked per row and installed in the background while the window is
/// used. Finishing writes the settings file; the login item is a scratch file under test.
async fn first_run(c: &mut Ctx) {
    let s = &c.s;
    s.wait_js("document.querySelector('#first-run')?.open", 20, TRUE).await;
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
    s.wait_js("document.querySelector('#toast')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("cancelled"))).await;
    s.wait_js("!document.querySelector('#health-download')", 10, TRUE).await;
    assert!(comps.join("test-slow").join("component.json").exists(), "the working copy stays");
    assert!(!comps.join("test-slow.new").exists());
    // Remove: gone from disk, offered again.
    s.click("#open-settings").await;
    s.wait_js("document.querySelector('#settings')?.open", 5, TRUE).await;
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

/// The test card opens in the import view with everything new; untick a pair, name a shoot.
async fn import_preview(c: &mut Ctx) {
    let s = &c.s;
    let card = s.route.card_label();
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 20, |v| v == &json!(card)).await;
    let label =
        s.wait_js("document.querySelector('#import-btn')?.textContent", 60, |v| v.as_str().is_some_and(|s| s.starts_with("Import "))).await;
    println!("import button: {label}");
    let meta = s.js("return document.querySelector('#main .toolbar .meta')?.textContent").await;
    assert_eq!(meta, json!("16 photos and 3 clips · 16 photos and 3 clips new"), "16 RAW+JPEG pairs + 3 clips (D10 units)");
    // Everything on the card is new: every photo, plus each clip and its XML (not the THMBNL thumbnails).
    let to_import: Vec<PathBuf> = walk_files(&s.route.card_src())
        .into_iter()
        .filter(|p| !p.components().any(|c| c.as_os_str() == "THMBNL"))
        .filter(|p| p.extension().is_some_and(|e| ["arw", "jpg", "mp4", "xml"].contains(&e.to_string_lossy().to_lowercase().as_str())))
        .collect();
    let bytes: u64 = to_import.iter().map(|p| std::fs::metadata(p).unwrap().len()).sum();
    let size =
        if bytes >= 1_000_000_000 { format!("{:.1} GB", bytes as f64 / 1e9) } else { format!("{} MB", (bytes as f64 / 1e6).round()) };
    assert_eq!(to_import.len(), 38, "32 photo files + 3 clips + 3 XML");
    assert_eq!(label, json!(format!("Import 16 photos and 3 clips · {size}")));

    // Untick one photo (a RAW+JPEG pair) with X on the focused tile: totals drop by two files. (Clicking its
    // tick box isn't possible on WebKit, macOS and Linux: the box sits inside the tile's <button>, so a click
    // there hits the button; Stream F moves the box out, then this can be a click on every platform.)
    let hit = s.js("const p = document.querySelector('section.day:nth-of-type(2) .tile .pick'), r = p.getBoundingClientRect(); return document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) === p").await;
    println!("  tick box receives a click at its centre: {hit}");
    s.press_on("section.day:nth-of-type(2) .tile", "x").await;
    s.wait_js("document.querySelector('#import-btn').textContent", 5, |v| {
        v.as_str().is_some_and(|s| s.starts_with("Import 15 photos and 3 clips"))
    })
    .await;
    // Name the first photo day's shoot (typed into the field).
    let day = s.js("return document.querySelector('section.day:nth-of-type(2) .shoot-name').id.slice(5)").await;
    c.day = day.as_str().unwrap().to_string();
    c.year = c.day[..4].to_string();
    s.click("section.day:nth-of-type(2) .shoot-name").await;
    for ch in "Fiesta del Sol".chars() {
        s.press(&ch.to_string()).await;
    }
    let chip = s.js("return document.querySelector('section.day:nth-of-type(2) .chip-path').textContent").await;
    assert!(chip.as_str().unwrap().ends_with(&format!("{} Fiesta del Sol", c.day)), "chip previews the folder name: {chip}");
    s.js("document.querySelector('#main').scrollTo(0, 1e9); return 1").await;
    s.wait_js("[...document.querySelectorAll('.tile img')].filter(i => i.complete && i.naturalWidth > 0).length", 30, |v| {
        v.as_u64().unwrap_or(0) >= 19
    })
    .await;
    s.js("document.querySelector('#main').scrollTo(0, 0); return 1").await;
    s.shot("02-import").await;
}

/// Confirm, import, and check the files on disk.
async fn import_run(c: &mut Ctx) {
    let s = &c.s;
    s.click("#import-btn").await;
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.shot("03-confirm").await;
    s.click("#confirm button[value=go]").await;
    // Catch the progress panel if the copy is still running.
    if s.js("return !!document.querySelector('#ins-foot .progress')").await == json!(true) {
        s.shot("03b-importing").await;
    }
    let done = s.wait_js("document.querySelector('#ins-foot .summary .big')?.textContent", 120, Value::is_string).await;
    s.shot("04-done").await;
    assert_eq!(done, json!("15 photos and 3 clips imported"), "in photos and clips (D10)");
    let hint = s.js("return document.querySelector('#ins-foot .summary .hint').textContent").await;
    let hint = hint.as_str().unwrap();
    assert!(hint.starts_with("36 files, ") && hint.contains("checksums verified") && hint.contains("30 backed up"), "{hint}");
    // Every day the import filled is listed, each opening in the library (J2-11): one photo day, one clip day.
    let days = s.js("return [...document.querySelectorAll('#imported-days li button')].map(b => b.textContent)").await;
    assert_eq!(days.as_array().map(Vec::len), Some(2), "{days}");
    // The Import button is back for what's left (J2-02): the unticked photo.
    let again = s.wait_js("document.querySelector('#import-btn')?.textContent", 30, Value::is_string).await;
    assert_eq!(again, json!("No shots ticked"), "the button stays, for the photo you left unticked");
    // R1/R4: the done state says whether the card can be formatted, and what's only on it: the
    // photo left unticked above.
    let verdict = s.js("return document.querySelector('#ins-foot #import-verdict')?.textContent").await;
    assert_eq!(verdict, json!("Not safe to format: 1 photo not ticked."));
    assert_eq!(s.js("return !!document.querySelector('#import-failures')").await, json!(false), "nothing failed");
    let run = s.run();
    assert_eq!(count_files(&run.join("Photos")), 30);
    assert_eq!(count_files(&run.join("Backup").join("Photos")), 30, "backup mirrors the photos");
    assert_eq!(count_files(&run.join("Videos")), 6);
    let folder = format!("{} Fiesta del Sol", c.day);
    assert!(run.join("Photos").join(&c.year).join(&folder).is_dir(), "named shoot folder");
    assert!(run.join("Backup").join("Photos").join(&c.year).join(&folder).is_dir(), "backup mirrors the name");
}

/// Idempotent: the same card now has only the unticked shot new.
async fn import_again_nothing_new(c: &mut Ctx) {
    c.s.wait_js("document.querySelector('#main .toolbar .meta')?.textContent", 30, |v| v == &json!("16 photos and 3 clips · 1 photo new"))
        .await;
    // B2: a dimmed tile says why it isn't new.
    let chips = c.s.js("return [...document.querySelectorAll('#main .tile.dim .chip.reason')].map(x => x.textContent)").await;
    let chips = chips.as_array().unwrap();
    assert_eq!(chips.len(), 18, "every imported photo and clip: {chips:?}");
    assert!(chips.iter().all(|x| x == "In library"), "{chips:?}");
}

/// Library: day cards → a day, culled, every burst frame shown (S).
async fn library_day(c: &mut Ctx) {
    let s = &c.s;
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.wait_js("[...document.querySelectorAll('.day-card img')].every(i => i.complete)", 30, TRUE).await;
    s.shot("05-library").await;
    s.click(".day-card:last-of-type").await;
    s.wait_js("!document.querySelector('#main .toolbar').textContent.includes('Analysing')", 30, TRUE).await;
    s.press("s").await;
    s.wait_js("document.querySelectorAll('.tile img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) >= 7).await;
    let title = s.js("return document.querySelector('#main .toolbar h1').textContent").await;
    assert!(title.as_str().unwrap().contains("November"), "day title is a readable date: {title}");
}

/// Lightroom's keys on a focused tile: P/U flags, 3 stars, 7 yellow, Mod+Z undoes, 0 clears; Mod+/ lists them.
async fn marks_with_keys(c: &mut Ctx) {
    let s = &c.s;
    let state = s.run().join("Photos").join(".siftshot");
    let saved = |f: &str| std::fs::read_to_string(state.join(f)).unwrap_or_default();
    s.press_on(".tile", "p").await;
    s.wait_js("document.querySelector('.tile').classList.contains('flag-pick')", 5, TRUE).await;
    assert!(saved("flags.json").contains("\"pick\""), "pick saved with the library: {}", saved("flags.json"));
    s.press("u").await;
    s.wait_js("document.querySelector('.tile').classList.contains('flag-pick')", 5, |v| v == &json!(false)).await;
    s.press("3").await;
    s.wait_js("document.querySelector('.tile .badge.stars')?.textContent", 5, |v| v == &json!("★★★")).await;
    s.press("7").await;
    s.wait_js("!!document.querySelector('.tile .badge.label')", 5, TRUE).await;
    wait_for(5, || saved("ratings.json").contains(": 3") && saved("labels.json").contains("Yellow")).await;
    s.press("Mod+z").await;
    s.wait_js("!!document.querySelector('.tile .badge.label')", 5, |v| v == &json!(false)).await;
    wait_for(5, || !saved("labels.json").contains("Yellow")).await;
    s.press("0").await;
    s.wait_js("!!document.querySelector('.tile .badge.stars')", 5, |v| v == &json!(false)).await;
    s.press("Mod+/").await;
    let help = s.wait_js("document.querySelector('#shortcuts')?.textContent", 5, Value::is_string).await;
    assert!(help.as_str().unwrap().contains("Set the star rating") && help.as_str().unwrap().contains("Colour label"), "{help}");
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#shortcuts')", 5, |v| v == &json!(false)).await;
}

/// Arrow keys move focus between shots.
async fn grid_arrow_keys(c: &mut Ctx) {
    let s = &c.s;
    s.press_on(".tile", "ArrowRight").await;
    s.press("ArrowRight").await;
    let idx = s.js("return [...document.querySelectorAll('.tile')].indexOf(document.activeElement)").await;
    assert_eq!(idx, json!(2), "ArrowRight moves focus");
    s.shot("06-day").await;
}

/// Enter opens the loupe on the focused shot: camera details, filmstrip, sidebar; arrows and F6.
async fn loupe(c: &mut Ctx) {
    let s = &c.s;
    s.press("Enter").await;
    let exif =
        s.wait_js("document.querySelector('#viewer-exif')?.textContent", 20, |v| v.as_str().is_some_and(|s| s.contains("ILCE-7M5"))).await;
    println!("viewer exif: {exif}");
    // The full-size preview has replaced the quick one.
    s.wait_js("(() => { const i = document.querySelector('#viewer-img'); return !!i && i.complete && i.naturalWidth > 0 && i.src.endsWith('w=2560'); })()", 20, TRUE).await;
    let covered = s.js("const a = document.querySelector('#viewer-img').getBoundingClientRect(), b = document.querySelector('#viewer-info').getBoundingClientRect(); return a.bottom > b.top + 1").await;
    assert_eq!(covered, json!(false), "viewer image covers the info bar");
    s.shot("07-viewer").await;
    let films = s.js("return [document.querySelectorAll('#filmstrip .film').length, document.querySelectorAll('#main .tile').length, [...document.querySelectorAll('#filmstrip .film')].findIndex(f => f.getAttribute('aria-selected') === 'true')]").await;
    assert_eq!(films[0], films[1], "filmstrip holds every shot in the day");
    assert_eq!(films[2], json!(2), "filmstrip highlights the open shot");
    let sidebar = s.js("const r = document.querySelector('.sidebar').getBoundingClientRect(), v = document.querySelector('#viewer').getBoundingClientRect(); return r.width > 100 && v.left >= r.right - 1").await;
    assert_eq!(sidebar, json!(true), "sidebar stays visible beside the loupe");
    s.click("#filmstrip .film:first-child").await;
    s.wait_js("document.querySelector('#viewer-title').textContent", 5, |v| v.as_str().is_some_and(|s| s.contains("1 of"))).await;
    s.press("ArrowRight").await;
    s.press("ArrowRight").await;
    s.wait_js("document.querySelector('#viewer-title').textContent", 5, |v| v.as_str().is_some_and(|s| s.contains("3 of"))).await;
    s.press("F6").await;
    s.wait_js("document.querySelector('#filmstrip').hidden", 5, TRUE).await;
    s.press("F6").await;
    s.wait_js(
        "!document.querySelector('#filmstrip').hidden && [...document.querySelectorAll('#filmstrip img')].every(i => i.complete)",
        10,
        TRUE,
    )
    .await;
    s.shot("07a-loupe-filmstrip").await;
}

/// D opens the develop panel; exposure re-renders the preview on the GPU (WebGL2).
async fn develop_open(c: &mut Ctx) {
    let s = &c.s;
    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 10, TRUE).await;
    s.js("const r = [...document.querySelectorAll('.develop .slider input')].find(i => i.closest('label').textContent.includes('Exposure')); r.value = '0.7'; r.dispatchEvent(new Event('input', {bubbles: true})); return 1").await;
    s.wait_js(
        "(() => { const v = document.querySelector('#viewer-canvas'); return !!v && !v.classList.contains('under') && v.width > 0; })()",
        20,
        TRUE,
    )
    .await;
    s.shot("07c-develop").await;
}

/// R11: a focused slider keeps its own keys (arrows) and every other shortcut still works (`\` = before,
/// Esc); after a drag too (the slider lets go of focus on pointerup).
async fn slider_focus_keeps_shortcuts(c: &mut Ctx) {
    let s = &c.s;
    let exposure = tag(
        s,
        "[...document.querySelectorAll('.develop .slider input')].find(i => i.closest('label').textContent.includes('Exposure'))",
        "exposure",
    )
    .await;
    let get = format!("return document.querySelector('{exposure}').value");
    let value = || s.js(&get);
    // Keyboard: focus the slider, the arrow nudges it, then `\` shows the photo before its edit.
    let v0 = value().await;
    s.press_on(&exposure, "ArrowRight").await;
    let v1 = value().await;
    assert_ne!(v0, v1, "the focused slider takes the arrow key");
    s.press("\\").await;
    s.wait_js("!!document.querySelector('#viewer-before')", 3, TRUE).await;
    s.press("\\").await;
    s.wait_js("!document.querySelector('#viewer-before')", 3, TRUE).await;
    // Mouse: drag the slider, then `\` again.
    s.drag(&exposure, (0.5, 0.5), (24.0, 0.0)).await;
    s.press("\\").await;
    s.wait_js("!!document.querySelector('#viewer-before')", 3, TRUE).await;
    s.press("\\").await;
    s.wait_js("!document.querySelector('#viewer-before')", 3, TRUE).await;
    // Esc after the drag leaves Edit (Esc order: zoom, then crop or Edit, then the loupe); D brings it back.
    s.press("Escape").await;
    s.wait_js("!document.querySelector('.develop') && !!document.querySelector('#viewer')", 3, TRUE).await;
    s.press("d").await;
    s.wait_js("!!document.querySelector('.develop')", 5, TRUE).await;
}

/// Export writes a JPEG with the camera's metadata.
async fn develop_export(c: &mut Ctx) {
    let s = &c.s;
    s.click(".develop footer .btn.primary").await;
    let exported =
        s.wait_js("document.querySelector('#toast')?.textContent", 60, |v| v.as_str().is_some_and(|s| s.starts_with("Exported"))).await;
    println!("develop: {exported}");
    let ex_dir = s.run().join("Exports");
    let jpgs: Vec<PathBuf> = walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
    assert!(!jpgs.is_empty(), "an export was written under {}", ex_dir.display());
    let meta = s.siftshot_info(&jpgs[0]);
    assert!(meta.contains("taken: Some("), "export carries the shot time: {meta}");
}

/// R opens the crop frame; 1:1, the straighten tool, then R again gives a square, straightened preview.
async fn crop_and_straighten(c: &mut Ctx) {
    let s = &c.s;
    s.press("r").await;
    s.wait_js("!!document.querySelector('.overlay .frame')", 10, TRUE).await;
    let square =
        tag(s, "[...document.querySelectorAll('.develop .aspects button')].find(b => b.textContent === '1:1')", "aspect-1-1").await;
    s.click(&square).await;
    s.wait_js("(() => { const r = document.querySelector('.overlay .frame').getBoundingClientRect(); return Math.abs(r.width - r.height) < 2; })()", 5, TRUE).await;
    s.shot("07d-crop").await;
    // Straighten tool: Ctrl+drag along a line 3° downhill to the right → Angle −3.0°. (Synthetic pointer
    // events: Ctrl+drag is a right-button drag on macOS, so the real gesture differs per platform.)
    s.js("const o = document.querySelector('.overlay'), r = o.getBoundingClientRect(); const x0 = r.left + 40, y0 = r.top + r.height / 2, x1 = x0 + 300, y1 = y0 + 300 * Math.tan(3 * Math.PI / 180); const ev = (t, x, y) => o.dispatchEvent(new PointerEvent(t, {clientX: x, clientY: y, ctrlKey: true, bubbles: true, pointerId: 1})); ev('pointerdown', x0, y0); ev('pointermove', x1, y1); ev('pointerup', x1, y1); return 1").await;
    let ang = s
        .wait_js(
            "[...document.querySelectorAll('.develop .slider')].find(l => l.textContent.includes('Angle')).querySelector('output').textContent",
            5,
            |v| v.as_str() == Some("-3.0°"),
        )
        .await;
    println!("straighten tool: {ang}");
    s.press("r").await;
    let square = s.wait_js("(() => { const i = document.querySelector('#viewer-canvas'); return !document.querySelector('.overlay') && i.width > 0 ? Math.abs(i.width - i.height) : -1; })()", 20, |v| v.as_i64().is_some_and(|d| (0..=2).contains(&d))).await;
    println!("crop square diff: {square}");
}

/// The GPU preview matches the Rust renderer that exports use (straighten + crop + exposure); E closes develop.
async fn gpu_matches_export(c: &mut Ctx) {
    let s = &c.s;
    // The straightened, square edit is saved (the parity check reads it back).
    s.wait_js("(async () => { const path = document.querySelector('#viewer-canvas').dataset.path; const e = await window.__TAURI__.core.invoke('get_edit', {path}); return e.angle < -2.9; })()", 10, TRUE).await;
    s.js("window.__parity = null; (async () => { const cv = document.querySelector('#viewer-canvas'), path = cv.dataset.path; const edit = await window.__TAURI__.core.invoke('get_edit', {path}); const url = await window.__TAURI__.core.invoke('develop_preview', {path, edit, max: 2400}); const im = new Image(); im.src = url; await im.decode(); const W = 96, H = Math.round(W * cv.height / cv.width); const shrink = (src, w, h) => { let cur = src, cw = src.width || src.naturalWidth, ch = src.height || src.naturalHeight; do { cw = Math.max(w, Math.round(cw / 2)); ch = Math.max(h, Math.round(ch / 2)); const k = document.createElement('canvas'); k.width = cw; k.height = ch; const g = k.getContext('2d'); g.imageSmoothingQuality = 'high'; g.drawImage(cur, 0, 0, cw, ch); cur = k; } while (cw > w || ch > h); return cur.getContext('2d').getImageData(0, 0, w, h).data; }; const px = (src) => shrink(src, W, H); const a = px(cv), b = px(im); let d = 0; const sg = [0, 0, 0]; for (let i = 0; i < a.length; i += 4) { for (let k = 0; k < 3; k++) { d += Math.abs(a[i+k] - b[i+k]); sg[k] += (a[i+k] - b[i+k]) / (W * H); } } window.__gpuUrl = cv.toDataURL('image/png'); window.__rustUrl = url; window.__parity = {diff: d / (W * H * 3), signed: sg.map(v => +v.toFixed(2)), angle: edit.angle, exposure: edit.exposure, gpu: [cv.width, cv.height], rust: [im.naturalWidth, im.naturalHeight]}; })().catch(e => window.__parity = {error: String(e)}); return 1").await;
    let parity = s.wait_js("window.__parity", 30, |v| !v.is_null()).await;
    println!("gpu vs rust: {parity}");
    if std::env::var("SIFTSHOT_E2E_DUMP").is_ok() {
        use base64::Engine as _;
        for (k, f) in [("__gpuUrl", "gpu.png"), ("__rustUrl", "rust.jpg")] {
            let u = s.js(&format!("return window.{k}")).await;
            let b64 = u.as_str().unwrap().split(',').nth(1).unwrap();
            std::fs::write(s.run().join(f), base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
        }
    }
    // The Linux route renders WebGL in software (Mesa llvmpipe under Xvfb), about one level darker.
    let bias = if s.route.platform == siftshot_e2e::Platform::Linux { 1.5 } else { 1.0 };
    assert!(
        parity["diff"].as_f64().is_some_and(|d| d < 2.0)
            && parity["signed"].as_array().is_some_and(|v| v.iter().all(|x| x.as_f64().unwrap_or(9.0).abs() < bias))
            && parity["angle"].as_f64().is_some_and(|a| a < -2.9),
        "GPU preview matches the export renderer: {parity}"
    );
    s.press("e").await; // E: the plain loupe (D never toggles, D4)
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
}

/// A click zooms to 100% on the in-camera preview; Esc back to fit, Esc again to the grid (focus returns).
async fn zoom_and_back(c: &mut Ctx) {
    let s = &c.s;
    s.click("#viewer-img").await;
    // Full resolution: larger than the 2560 px picture the viewer fits to the screen.
    s.wait_js("document.querySelector('.viewer-stage.zoomed:not(.loading) img')?.naturalWidth", 30, |v| v.as_u64().unwrap_or(0) > 2560)
        .await;
    s.shot("07b-viewer-100").await;
    s.press("Escape").await;
    s.wait_js("!!document.querySelector('#viewer') && !document.querySelector('.viewer-stage').classList.contains('zoomed')", 5, TRUE)
        .await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let refocus = s.js("return [...document.querySelectorAll('.tile')].indexOf(document.activeElement)").await;
    assert_eq!(refocus, json!(2), "closing the viewer returns focus to the shot");
}

/// Opening a library file (Explorer/Finder menu, siftshot:// link) lands on its day, in the loupe; G to the grid.
async fn deep_link(c: &mut Ctx) {
    let s = &c.s;
    let target = s.js("return document.querySelector('#libraries li:first-child .sub').textContent").await;
    let photos_root = target.as_str().unwrap().to_string();
    let year_dir = s.route.local(&siftshot_e2e::route::join_app(s.route.platform, &photos_root, &[&c.year]));
    let want = std::fs::read_dir(&year_dir).unwrap().flatten().find(|e| e.file_name().to_string_lossy().contains("Fiesta")).unwrap().path();
    let file = std::fs::read_dir(&want)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ARW"))
        .max()
        .unwrap();
    let app_file =
        siftshot_e2e::route::join_app(s.route.platform, &photos_root, &[&c.year, &want.file_name().unwrap().to_string_lossy(), &file]);
    s.js(&format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(app_file))).await;
    let stem = file.trim_end_matches(".ARW").to_string();
    s.wait_js("!!document.querySelector('#viewer') && document.querySelector('#viewer-title').textContent", 20, |v| {
        v.as_str().is_some_and(|s| s.starts_with(&stem))
    })
    .await;
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

/// An H.264 clip plays natively; Sony-style 10-bit 4:2:2 HEVC through the live preview stream (ffmpeg →
/// fragmented MP4 → Media Source); L skips 5 s on; hovering the timeline shows a thumbnail and the time.
async fn video(c: &mut Ctx) {
    let s = &c.s;
    let videos: Vec<PathBuf> =
        walk_files(&s.run().join("Videos")).into_iter().filter(|p| p.extension().is_some_and(|e| e == "MP4")).collect();
    // A real card's clips (all Sony 4:2:2) only need to play; the synthetic card has one of each kind.
    let real_card = s.route.dir.join("real-card").exists();
    let cases: Vec<(String, Option<bool>)> = if real_card {
        videos.first().map(|v| (v.file_name().unwrap().to_string_lossy().into_owned(), None)).into_iter().collect()
    } else {
        vec![("C2039.MP4".into(), Some(false)), ("C2041.MP4".into(), Some(true))]
    };
    for (clip, want_preview) in cases {
        let Some(local_clip) = videos.iter().find(|p| p.file_name().is_some_and(|n| *n == *clip)) else { panic!("{clip} imported") };
        let rel: Vec<String> =
            local_clip.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
        let t = open_and_play(s, &s.app(&rel), &clip).await;
        let badge = s.js("return !!document.querySelector('.player .badge')").await;
        println!("video {clip}: playing at {t}, preview stream: {badge}");
        if let Some(p) = want_preview {
            assert_eq!(badge, json!(p), "{clip}: native playback vs preview stream");
        }
        let preview = badge == json!(true);
        // L: 5 s on, as on YouTube; playback continues from there.
        s.press_on(".player", "l").await;
        played_past(s, &clip, 3.3, 30).await;
        s.hover(".player .bar", (0.5, 0.5)).await;
        s.wait_js("document.querySelector('.player .peek .when')?.textContent", 10, |v| v.as_str().is_some_and(|s| s.contains(':'))).await;
        s.wait_js("!!document.querySelector('.player .peek .thumb')", 20, TRUE).await;
        s.shot(if preview { "07f-video-preview" } else { "07e-video" }).await;
        s.press("g").await;
        s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    }
    if real_card {
        return;
    }
    // The webview may fail to decode a clip it said it plays, on the first frame or mid-clip (Linux:
    // GStreamer 1.26 can fail to map a frame from the GL buffer pool, WebKit bug 309438). The player then
    // switches to the preview stream where it was and keeps playing. The error event stands in for the
    // webview's; the rest is the real player.
    let clip = "C2039.MP4";
    let local_clip = videos.iter().find(|p| p.file_name().is_some_and(|n| *n == *clip)).unwrap();
    let rel: Vec<String> = local_clip.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
    open_and_play(s, &s.app(&rel), clip).await;
    let at = s.js("const v = document.querySelector('.player video'), t = v.currentTime; v.dispatchEvent(new Event('error')); return t").await;
    let at = at.as_f64().unwrap();
    s.wait_js("!!document.querySelector('.player .badge')", 10, TRUE).await;
    let t = played_past(s, clip, at + 0.5, 30).await;
    println!("video {clip}: decode error at {at:.2} s, preview stream playing at {t:.2} s");
    assert!(t < at + 4.0, "{clip}: the preview stream carries on from {at} s, not from the start (at {t})");
    assert_eq!(s.js("return document.querySelector('.player .err')?.textContent ?? null").await, Value::Null, "{clip}: no error shown");
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

/// Open a clip in the viewer and play it with the big play button once the player has its source (the
/// file or the preview stream), as a person would; returns the time once it played past 1 s.
async fn open_and_play(s: &Session, app_path: &str, clip: &str) -> f64 {
    s.js(&format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(app_path))).await;
    s.wait_js("!!document.querySelector('#viewer .player video')", 20, TRUE).await;
    s.js(PLAYER_LOG).await;
    s.wait_js("!!document.querySelector('.player video').currentSrc && !!document.querySelector('.player .big')", 30, TRUE).await;
    s.js("document.querySelector('.player video').muted = true; return 1").await;
    s.click(".player .big").await;
    let t = played_past(s, clip, 1.0, 40).await;
    println!("VIDFLAKE-DIAG events {clip}: {}", s.js("return JSON.stringify(window.__vlog)").await); // VIDFLAKE-DIAG
    t
}

// ---------- marks, cull and the day view's data (stream A1: R5–R7, R9, R15, R16, R18–R21) ----------

/// The photo library's year folder, here.
fn photos_year(c: &Ctx) -> PathBuf {
    c.s.run().join("Photos").join(&c.year)
}

/// A new day folder in the photo library holding copies of the card's first `n` RAW+JPEG pairs (a
/// first visit analyses them afresh). Returns its library-relative path (`2026/<folder>`).
fn add_day(c: &Ctx, folder: &str, n: usize) -> String {
    let dir = photos_year(c).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    let dcim = c.s.route.card_src().join("DCIM").join("100MSDCF");
    let mut arws: Vec<PathBuf> =
        std::fs::read_dir(&dcim).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "ARW")).collect();
    arws.sort();
    for a in arws.iter().take(n) {
        for f in [a.clone(), a.with_extension("JPG")] {
            std::fs::copy(&f, dir.join(f.file_name().unwrap())).unwrap();
        }
    }
    format!("{}/{folder}", c.year)
}

/// Tell the app files landed in `days`, as the tether receiver does after filing a camera's upload.
async fn tether_batch(s: &Session, imported: usize, days: &[&str]) {
    let b = json!({ "imported": imported, "days": days, "skipped": 0, "errors": [], "segment": null });
    s.js(&format!("window.__TAURI__.event.emit('tether-batch', {b}); return 1")).await;
}

/// R19: a clip takes stars in the grid like a photo (marks no longer need an analysis).
async fn rate_a_clip(c: &mut Ctx) {
    let s = &c.s;
    let state = s.run().join("Videos").join(".siftshot");
    s.wait_js("document.querySelectorAll('#main .tile .video-mark').length", 10, |v| v.as_u64().unwrap_or(0) > 0).await;
    let clip = tag(s, "document.querySelector('#main .tile .video-mark').closest('.tile')", "clip").await;
    s.press_on(&clip, "3").await;
    s.wait_js(&format!("document.querySelector('{clip} .badge.stars')?.textContent"), 5, |v| v == &json!("★★★")).await;
    wait_for(5, || std::fs::read_to_string(state.join("ratings.json")).unwrap_or_default().contains(": 3")).await;
    s.press("0").await;
    s.wait_js(&format!("!document.querySelector('{clip} .badge.stars')"), 5, TRUE).await;
}

/// R9: P flags a photo at once while the day is still being analysed, and the analysis arriving
/// afterwards keeps it.
async fn mark_during_slow_analysis(c: &mut Ctx) {
    let s = &c.s;
    let rel = add_day(c, &format!("{}-09 Slow analysis", &c.day[..7]), 16);
    tether_batch(s, 32, &[&rel]).await;
    s.wait_js("document.querySelector('#toast button')?.textContent", 10, |v| v == &json!("Show")).await;
    s.click("#toast button").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64() == Some(16)).await;
    let analysing = "document.querySelector('#main .toolbar').textContent.includes('Analysing')";
    s.wait_js(analysing, 5, TRUE).await;
    s.press_on("#main .tile", "p").await;
    s.wait_js("document.querySelector('#main .tile').classList.contains('flag-pick')", 3, TRUE).await;
    assert_eq!(s.js(&format!("return {analysing}")).await, json!(true), "the flag showed while the day was still being analysed");
    s.shot("12-mark-while-analysing").await;
    s.wait_js(&format!("!{analysing}"), 90, TRUE).await;
    assert_eq!(
        s.js("return document.querySelector('#main .tile').classList.contains('flag-pick')").await,
        json!(true),
        "the analysis kept the flag"
    );
}

/// R6 (D3): Picks counts and shows your P flags only, never the suggestions.
async fn picks_filter_counts_flags_only(c: &mut Ctx) {
    let s = &c.s;
    let suggested = s.js("return document.querySelectorAll('#main .tile .chip.sug').length").await;
    assert!(suggested.as_u64().unwrap_or(0) >= 3, "the analysis suggests picks here (else this step proves nothing): {suggested}");
    s.press_on("#main .tile:nth-child(2)", "p").await;
    s.wait_js("document.querySelector('#day-counts').textContent", 5, |v| v.as_str().is_some_and(|t| t.contains("2 picks"))).await;
    s.click("#main [data-filter=picks]").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 5, |v| v.as_u64() == Some(2)).await;
    s.shot("13-picks-filter").await;
}

/// R15: the next day opens with every shot shown (the filter, bursts and selection start afresh).
async fn next_day_resets_filter(c: &mut Ctx) {
    let s = &c.s;
    let fiesta =
        tag(s, "[...document.querySelectorAll('.tree button.day')].find(b => b.dataset.day.endsWith('Fiesta del Sol'))", "tree-fiesta")
            .await;
    s.click(&fiesta).await;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("Fiesta"))).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 10, |v| v.as_u64() == Some(15)).await;
    let all = s.js("return document.querySelector('#main [data-filter=all]').getAttribute('aria-pressed')").await;
    assert_eq!(all, json!("true"), "the new day shows All");
}

/// R20 (D3): an automatic verdict (here a black frame: Misfire) is a chip and a "Suggested rejects"
/// filter, never a dimmed reject; X and U act on it like on any photo.
async fn automatic_verdict_is_not_a_reject(c: &mut Ctx) {
    let s = &c.s;
    let rel = add_day(c, &format!("{}-10 Misfire", &c.day[..7]), 2);
    // A black frame, drawn by the page and written into the day.
    let url = s.js("const k = document.createElement('canvas'); k.width = 1600; k.height = 1200; const g = k.getContext('2d'); g.fillStyle = '#000'; g.fillRect(0, 0, 1600, 1200); return k.toDataURL('image/jpeg', 0.9)").await;
    use base64::Engine as _;
    let jpg = base64::engine::general_purpose::STANDARD.decode(url.as_str().unwrap().split(',').nth(1).unwrap()).unwrap();
    std::fs::write(photos_year(c).join(rel.split('/').nth(1).unwrap()).join("BLACK0001.JPG"), jpg).unwrap();
    tether_batch(s, 5, &[&rel]).await;
    s.wait_js("document.querySelector('#toast button')?.textContent", 10, |v| v == &json!("Show")).await;
    s.click("#toast button").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64() == Some(3)).await;
    s.wait_js("!document.querySelector('#main .toolbar').textContent.includes('Analysing')", 60, TRUE).await;
    let black = tag(
        s,
        "[...document.querySelectorAll('#main .tile')].find(t => [...t.querySelectorAll('.chip')].some(x => x.textContent === 'Misfire'))",
        "misfire",
    )
    .await;
    let look = format!(
        "(() => {{ const t = document.querySelector('{black}'); return [t.classList.contains('rejected'), getComputedStyle(t.querySelector('img')).opacity]; }})()"
    );
    s.wait_js(&look, 5, |v| v == &json!([false, "1"])).await;
    s.shot("14-misfire-chip").await;
    s.click("#main [data-filter=suggested]").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 5, |v| v.as_u64() == Some(1)).await;
    s.click("#main [data-filter=all]").await;
    s.press_on(&black, "x").await;
    s.wait_js(&format!("document.querySelector('{black}').classList.contains('rejected')"), 5, TRUE).await;
    s.press("u").await;
    s.wait_js(&look, 5, |v| v == &json!([false, "1"])).await;
}

/// R16: a day whose folder can't be read says so (not an empty day), and reads again once it's back.
async fn unreadable_day_is_not_cached(c: &mut Ctx) {
    let s = &c.s;
    let dir = photos_year(c).join(format!("{}-10 Misfire", &c.day[..7]));
    let away = s.run().join("Misfire-away");
    s.click("#main .toolbar .btn.ghost").await; // All days
    s.wait_js("document.querySelectorAll('.day-card').length", 10, |v| v.as_u64().unwrap_or(0) >= 3).await;
    std::fs::rename(&dir, &away).unwrap();
    let card = tag(s, "[...document.querySelectorAll('.day-card')].find(b => b.textContent.includes('Misfire'))", "misfire-card").await;
    s.click(&card).await;
    let msg = s.wait_js("document.querySelector('#day-error')?.textContent", 10, Value::is_string).await;
    println!("  unreadable day: {msg}");
    s.shot("15-unreadable-day").await;
    std::fs::rename(&away, &dir).unwrap();
    s.click("#day-error .btn").await; // Try again
    s.wait_js("document.querySelectorAll('#main .tile').length", 10, |v| v.as_u64() == Some(3)).await;
}

/// R7 (+R21): a tethered batch into the open day adds its shots in place: the scroll position, your
/// marks and the tile size stay; at the bottom, the view follows the new shots.
async fn tether_batch_keeps_scroll_and_marks(c: &mut Ctx) {
    let s = &c.s;
    let fiesta =
        tag(s, "[...document.querySelectorAll('.tree button.day')].find(b => b.dataset.day.endsWith('Fiesta del Sol'))", "tree-fiesta")
            .await;
    s.click(&fiesta).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 10, |v| v.as_u64() == Some(15)).await;
    for _ in 0..8 {
        s.press("=").await; // biggest tiles: the day scrolls
    }
    s.wait_js("(() => { const m = document.querySelector('#main'); return m.scrollHeight - m.clientHeight; })()", 5, |v| {
        v.as_f64().unwrap_or(0.0) > 300.0
    })
    .await;
    s.press_on("#main .tile:nth-child(2)", "p").await;
    s.wait_js("document.querySelector('#main .tile:nth-child(2)').classList.contains('flag-pick')", 5, TRUE).await;
    let top = s.js("const m = document.querySelector('#main'); m.scrollTo(0, Math.round((m.scrollHeight - m.clientHeight) / 2)); return m.scrollTop").await;
    let dir = photos_year(c).join(format!("{} Fiesta del Sol", c.day));
    let rel = format!("{}/{} Fiesta del Sol", c.year, c.day);
    let add = |name: &str| {
        let last = walk_files(&dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "ARW")).max().unwrap();
        for ext in ["ARW", "JPG"] {
            std::fs::copy(last.with_extension(ext), dir.join(format!("{name}.{ext}"))).unwrap();
        }
    };
    add("DSC99901");
    tether_batch(s, 2, &[&rel]).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64() == Some(16)).await;
    let after = s.js("return document.querySelector('#main').scrollTop").await;
    assert!((after.as_f64().unwrap() - top.as_f64().unwrap()).abs() < 2.0, "scroll kept: {top} → {after}");
    assert_eq!(
        s.js("return document.querySelector('#main .tile:nth-child(2)').classList.contains('flag-pick')").await,
        json!(true),
        "marks kept"
    );
    // At the bottom: the new shot comes into view.
    s.js("const m = document.querySelector('#main'); m.scrollTo(0, m.scrollHeight); return 1").await;
    add("DSC99902");
    tether_batch(s, 2, &[&rel]).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64() == Some(17)).await;
    s.wait_js("(() => { const m = document.querySelector('#main'); return m.scrollHeight - m.clientHeight - m.scrollTop; })()", 5, |v| {
        v.as_f64().unwrap_or(99.0) < 4.0
    })
    .await;
    s.shot("16-tether-batch").await;
    s.press_on("#main .tile:nth-child(2)", "u").await;
    for _ in 0..8 {
        s.press("-").await;
    }
}

/// R18: the loupe opened from a month can flag a photo.
async fn mark_from_month_view(c: &mut Ctx) {
    let s = &c.s;
    let month = format!(".tree summary[data-month=\"{}\"] .ml", &c.day[..7]);
    s.click(&month).await;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("November"))).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.press_on("#main .tile", "Enter").await;
    s.wait_js("!!document.querySelector('#viewer')", 10, TRUE).await;
    let flags = s.run().join("Photos").join(".siftshot").join("flags.json");
    let picks = || std::fs::read_to_string(&flags).unwrap_or_default().matches("\"pick\"").count();
    let had = picks();
    s.press("p").await;
    s.wait_js("!!document.querySelector('#viewer-marks .flag.pick')", 5, TRUE).await;
    wait_for(5, || picks() == had + 1).await;
    s.press("p").await; // again: still a pick (Lightroom: P sets, U clears)
    s.press("u").await;
    s.wait_js("!document.querySelector('#viewer-marks .flag')", 5, TRUE).await;
}

/// R5: Export right after dragging a slider exports the photo as dragged (the save is awaited).
async fn export_right_after_a_drag(c: &mut Ctx) {
    let s = &c.s;
    s.press("d").await;
    s.wait_js(
        "!!document.querySelector('#viewer-canvas') && [...document.querySelectorAll('.develop .slider input')].every(i => !i.disabled)",
        20,
        TRUE,
    )
    .await;
    let exposure = tag(
        s,
        "[...document.querySelectorAll('.develop .slider input')].find(i => i.closest('label').textContent.includes('Exposure'))",
        "exposure-r5",
    )
    .await;
    let view = s.js("return document.querySelector('#viewer-canvas').dataset.path").await;
    let before = s.js(&format!("return (await window.__TAURI__.core.invoke('get_edit', {{path: {view}}})).exposure")).await;
    let ex_dir = s.run().join("Exports");
    let jpgs = || walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect::<Vec<_>>();
    let had = jpgs();
    s.drag(&exposure, (0.5, 0.5), (60.0, 0.0)).await;
    s.click(".develop footer .btn.primary").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 60, |v| v.as_str().is_some_and(|t| t.starts_with("Exported"))).await;
    let out = jpgs().into_iter().filter(|p| !had.contains(p)).max_by_key(|p| std::fs::metadata(p).unwrap().modified().unwrap());
    let out = out.unwrap_or_else(|| jpgs().into_iter().max_by_key(|p| std::fs::metadata(p).unwrap().modified().unwrap()).unwrap());
    let rel: Vec<String> = out.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let out_app = s.app(&rel.iter().map(String::as_str).collect::<Vec<_>>());
    // Mean brightness of the export, of the photo as saved now, and as it was before the drag.
    let r = s
        .js(&format!(
            "const inv = window.__TAURI__.core.invoke; const mean = async (path, edit) => {{ const url = await inv('develop_preview', {{path, edit, max: 400}}); const im = new Image(); im.src = url; await im.decode(); const k = document.createElement('canvas'); k.width = 64; k.height = Math.max(1, Math.round(64 * im.naturalHeight / im.naturalWidth)); const g = k.getContext('2d'); g.drawImage(im, 0, 0, k.width, k.height); const d = g.getImageData(0, 0, k.width, k.height).data; let t = 0; for (let i = 0; i < d.length; i += 4) t += d[i] + d[i + 1] + d[i + 2]; return t / (d.length / 4 * 3); }}; \
             const saved = await inv('get_edit', {{path: {view}}}); const ex = await mean({out}, await inv('get_edit', {{path: {out}}})); \
             return {{ex, now: await mean({view}, saved), old: await mean({view}, {{...saved, exposure: {before}}}), exposure: saved.exposure}}",
            out = json!(out_app)
        ))
        .await;
    println!("  export after a drag: {r}");
    let (ex, now, old) = (r["ex"].as_f64().unwrap(), r["now"].as_f64().unwrap(), r["old"].as_f64().unwrap());
    assert!((now - old).abs() > 6.0, "the drag changed the photo: {r}");
    assert!((ex - now).abs() < (ex - old).abs(), "the export has the dragged exposure, not the one before: {r}");
    s.press("e").await;
    s.wait_js("!document.querySelector('.develop')", 5, TRUE).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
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
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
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
    s.click("#set-people-on").await;
    s.click("#settings button[value=save]").await;
    wait_for(10, || saved()["people"]["enabled"] == json!(false)).await;
    s.wait_js("!document.querySelector('#settings')?.open", 5, TRUE).await; // the sheet is gone before the sidebar is clicked
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.click(".day-card:last-of-type").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    assert_eq!(s.js("return !!document.querySelector('[data-people-filter]')").await, json!(false), "no person filter while People is off");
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

// ---------- selection, focus and keys (stream A2: D1, D4, R10–R14, M8, M23, M24) ----------

/// The indices of the day's tiles for which `test` (a JS function of a tile) holds.
fn tiles_where(test: &str) -> String {
    format!("[...document.querySelectorAll('#main .tile')].map((t, i) => ({test})(t) ? i : -1).filter(i => i >= 0)")
}
const SELECTED: &str = "t => t.getAttribute('aria-selected') === 'true'";
const PICKED: &str = "t => t.classList.contains('flag-pick')";

/// R19 in the player (D4): 0–5 rate a clip even while the player has focus (seeking is J/L, Shift+←/→,
/// Home/End: no digits, so Shift+0–5 stay "rate and go on").
async fn video_digits_rate_the_clip(c: &mut Ctx) {
    let s = &c.s;
    let clip = walk_files(&s.run().join("Videos"))
        .into_iter()
        .find(|p| p.file_name().is_some_and(|n| n == "C2039.MP4"))
        .expect("C2039.MP4 imported");
    let rel: Vec<String> = clip.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
    s.js(&format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(s.app(&rel)))).await;
    s.wait_js("!!document.querySelector('#viewer .player video') && document.querySelector('.player video').duration > 0", 20, TRUE).await;
    let state = s.run().join("Videos").join(".siftshot");
    s.press_on(".player", "3").await;
    s.wait_js("document.querySelector('#viewer-marks .stars')?.textContent", 5, |v| v == &json!("★★★")).await;
    wait_for(5, || std::fs::read_to_string(state.join("ratings.json")).unwrap_or_default().contains(": 3")).await;
    s.press("Shift+ArrowRight").await;
    s.wait_js("(() => { const v = document.querySelector('.player video'); return v.currentTime / v.duration; })()", 10, |v| {
        v.as_f64().is_some_and(|f| f > 0.4)
    })
    .await;
    s.press("0").await;
    s.wait_js("!document.querySelector('#viewer-marks .stars')", 5, TRUE).await;
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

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
    let all = s.js(&format!("return {count}")).await; // (All collapses bursts; the other filters don't)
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
/// stays in Edit (no toggling), E back to the plain loupe, G the grid; F7 hides and shows the sidebar.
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
    s.press("d").await;
    assert_eq!(s.js("return !!document.querySelector('.develop')").await, json!(true), "D again keeps Edit open");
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

/// J10-01: a day is renamed in the app: the folder keeps its date and takes the name, and the
/// library's records follow it.
async fn rename_day(c: &mut Ctx) {
    let s = &c.s;
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.click(".day-card:last-of-type").await;
    s.click("#day-rename-btn").await;
    s.wait_js("document.activeElement?.id", 5, |v| v == &json!("day-rename-input")).await;
    for k in ["b", "e", "a", "c", "h"] {
        s.press(k).await;
    }
    s.press("Enter").await;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("beach"))).await;
    let photos = s.run().join("Photos");
    let renamed = std::fs::read_dir(&photos)
        .unwrap()
        .flatten()
        .filter(|y| y.path().is_dir())
        .flat_map(|y| std::fs::read_dir(y.path()).unwrap().flatten())
        .any(|d| d.file_name().to_string_lossy().ends_with(" beach"));
    assert!(renamed, "the day folder is called \"<date> beach\" on disk");
}

/// J9-05: rejects leave only through an explicit button and a confirm, to the OS Trash / Recycle
/// Bin, and Put back brings them back (with their flag).
async fn rejects_to_trash_and_back(c: &mut Ctx) {
    let s = &c.s;
    let files = |s: &Session| -> usize {
        let p = s.run().join("Photos");
        walk_files(&p).into_iter().filter(|f| !f.components().any(|c| c.as_os_str() == ".siftshot")).count()
    };
    let before = files(s);
    s.press_on(".tile", "x").await;
    s.wait_js("document.querySelector('.tile').classList.contains('rejected')", 5, TRUE).await;
    s.click("[data-filter=rejects]").await;
    s.click("#trash-rejects").await;
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.click("#confirm button[value=go]").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("Put back"))).await;
    let gone = files(s);
    assert!(gone < before, "the reject's files went to the Trash ({before} → {gone})");
    s.click("#toast button").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.starts_with("Put back"))).await;
    assert_eq!(files(s), before, "Put back restored every file");
    s.wait_js("document.querySelectorAll('.tile.rejected').length", 10, |v| v.as_u64().unwrap_or(0) >= 1).await;
    s.click("[data-filter=all]").await;
}

/// Tidy up: the old dump is found, checked, merged into the library, then undone.
async fn tidy_up(c: &mut Ctx) {
    let s = &c.s;
    s.wait_js("!document.querySelector('#tidy-section').hidden", 20, TRUE).await;
    s.click("#tidy button").await;
    s.wait_js("document.querySelectorAll('.tidy-row').length", 10, |v| v.as_u64().unwrap_or(0) >= 1).await;
    s.click("#tidy-foot .btn").await; // Check what would move
    let plan = s.wait_js("document.querySelector('.plan-cards')?.textContent", 60, Value::is_string).await;
    println!("tidy plan: {plan}");
    // J9-03: the plan says what happens to the originals (one drive here: renamed, nothing deleted).
    s.wait_js("document.querySelector('#tidy-plan .note')?.textContent", 5, |v| {
        v.as_str().is_some_and(|t| t.contains("Nothing is copied or deleted"))
    })
    .await;
    s.shot("10-tidy-plan").await;
    s.click("#merge-btn").await;
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.click("#confirm button[value=go]").await;
    let merged = s.wait_js("document.querySelector('#tidy-foot .summary .big')?.textContent", 60, Value::is_string).await;
    s.shot("11-tidy-done").await;
    assert!(merged.as_str().unwrap().starts_with('3'), "2 RAWs + 1 xmp merged: {merged}");
    let moved = c.old.join(format!("OLD_{}", c.arws.last().unwrap().file_name().unwrap().to_string_lossy()));
    assert!(!moved.exists(), "{} moved into the library", moved.display());
    // J9-01: the tidy-up is listed (from its log) with Undo, even after leaving the screen.
    s.wait_js("document.querySelector('#tidy-past')?.textContent", 10, |v| {
        v.as_str().is_some_and(|t| t.contains("3 files") && t.contains("Undo"))
    })
    .await;
    s.click("#tidy-foot .btn.ghost").await; // Undo tidy-up…
    // J9-11: Undo asks first, and says Lightroom work since is kept.
    s.wait_js("document.querySelector('#confirm')?.open", 5, TRUE).await;
    s.click("#confirm button[value=go]").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 30, |v| v.as_str().is_some_and(|s| s.contains("back"))).await;
    assert_eq!(std::fs::read_dir(&c.old).unwrap().flatten().filter(|e| e.path().is_file()).count(), 3, "undo put the dump back");
    s.wait_js("document.querySelector('#tidy-past')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("Undone"))).await;
}

// ---------- offload a card safely (stream SAFE-CARD) ----------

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

// ---------- tethering (Stream C1) ----------

const TETHER_PASSWORD: &str = "e2e-secret";

/// A camera's FTP transfer, as the camera drives it (std sockets: loopback only).
struct Camera {
    r: std::io::BufReader<std::net::TcpStream>,
    w: std::net::TcpStream,
}

impl Camera {
    fn connect(port: u16) -> Camera {
        let s = std::net::TcpStream::connect(("127.0.0.1", port)).expect("the app's FTP receiver");
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut c = Camera { r: std::io::BufReader::new(s.try_clone().unwrap()), w: s };
        assert!(c.line().starts_with("220"));
        c
    }
    fn line(&mut self) -> String {
        let mut l = String::new();
        std::io::BufRead::read_line(&mut self.r, &mut l).unwrap();
        l
    }
    fn cmd(&mut self, cmd: &str) -> String {
        std::io::Write::write_all(&mut self.w, format!("{cmd}\r\n").as_bytes()).unwrap();
        self.line()
    }
    fn stor(&mut self, name: &str, body: &[u8]) {
        let r = self.cmd("EPSV");
        assert!(r.starts_with("229"), "{r}");
        let port: u16 = r.split("|||").nth(1).unwrap().trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap();
        let mut d = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let r = self.cmd(&format!("STOR {name}"));
        assert!(r.starts_with("150"), "{r}");
        std::io::Write::write_all(&mut d, body).unwrap();
        drop(d);
        let r = self.line();
        assert!(r.starts_with("226"), "{r}");
    }
}

/// A card ARW as if just taken: every EXIF time in it set to now (so it's filed into today's segment).
fn shot_taken_now(arw: &Path) -> Vec<u8> {
    let mut b = std::fs::read(arw).unwrap();
    let now = chrono::Local::now().format("%Y:%m:%d %H:%M:%S").to_string();
    let is_time = |w: &[u8]| {
        w.iter().enumerate().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => *c == b':',
            10 => *c == b' ',
            _ => c.is_ascii_digit(),
        })
    };
    let mut found = 0;
    for i in 0..b.len().saturating_sub(19) {
        if is_time(&b[i..i + 19]) {
            b[i..i + 19].copy_from_slice(now.as_bytes());
            found += 1;
        }
    }
    assert!(found > 0, "no EXIF time in {}", arw.display());
    b
}

async fn tether_state(s: &Session, want: &str) -> String {
    s.wait_js("document.querySelector('#tether-status')?.dataset.state", 20, |v| v == &json!(want)).await;
    s.js("return document.querySelector('#tether-status').textContent").await.as_str().unwrap_or_default().trim().to_string()
}

async fn switch_tethering(s: &Session) {
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    s.click("#set-tether").await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    // "Settings saved" sits over the bar for a moment: wait until it's gone before clicking there.
    s.wait_js("document.querySelector('#toast').hidden", 10, TRUE).await;
}

/// D6 and R8: switching tethering on shows the bar ("Waiting for camera" with the address), a wrong
/// password shows "Login refused" in red with Open Settings, the camera's login "Connected"; a segment
/// name being typed survives a batch of shots arriving (R8), then Enter names the folder.
async fn tether_bar(c: &mut Ctx) {
    let s = &c.s;
    switch_tethering(s).await;
    let waiting = tether_state(s, "waiting").await;
    assert!(waiting.starts_with("Waiting for camera"), "{waiting}");
    let port: u16 = waiting.rsplit(':').next().unwrap().trim().parse().unwrap_or_else(|_| panic!("the bar shows the port: {waiting}"));
    s.shot("12-tether-waiting").await;

    let mut cam = Camera::connect(port);
    cam.cmd("USER camera");
    assert!(cam.cmd("PASS not-it").starts_with("530"));
    let refused = tether_state(s, "login-refused").await;
    assert!(refused.contains("Login refused") && refused.contains("127.0.0.1"), "{refused}");
    s.wait_js("!!document.querySelector('.tether-bar.failed #tether-settings')", 5, TRUE).await;
    drop(cam);

    let mut cam = Camera::connect(port);
    cam.cmd("USER camera");
    assert!(cam.cmd(&format!("PASS {TETHER_PASSWORD}")).starts_with("230"));
    let connected = tether_state(s, "connected").await;
    assert_eq!(connected, "Connected · 127.0.0.1");
    s.wait_js("!document.querySelector('.tether-bar.failed, #tether-settings')", 5, TRUE).await;
    assert!(cam.cmd("TYPE I").starts_with("200"));

    // R8: type a segment's name, and while the field still has it, a shot arrives and is filed.
    s.click("#new-segment").await;
    let name = ".tether-bar input[aria-label^='Name of segment']";
    s.wait_js(&format!("!!document.querySelector(\"{name}\")"), 10, TRUE).await;
    s.click(name).await;
    for k in ["V", "o", "w", "s"] {
        s.press(k).await;
    }
    s.wait_js(&format!("document.querySelector(\"{name}\").value"), 5, |v| v == &json!("Vows")).await;
    cam.stor("E2E00001.ARW", &shot_taken_now(&c.arws[0]));
    s.wait_js("document.querySelector('#tether-last')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.contains("(1 in this segment)")))
        .await;
    let kept = s.js(&format!("const i = document.querySelector(\"{name}\"); return [i.value, document.activeElement === i]")).await;
    assert_eq!(kept, json!(["Vows", true]), "the name being typed survives a batch (R8)");
    s.shot("13-tether-connected").await;
    s.press("Enter").await;
    let photos = s.run().join("Photos");
    wait_for(15, || {
        walk_files(&photos).iter().any(|p| {
            p.file_name().is_some_and(|n| n == "E2E00001.ARW") && p.parent().and_then(|d| d.file_name()).is_some_and(|d| d == "01 Vows")
        })
    })
    .await;

    // The camera leaves: waiting again, with the last shot still shown.
    assert!(cam.cmd("QUIT").starts_with("221"));
    tether_state(s, "waiting").await;
    s.wait_js("document.querySelector('#tether-last')?.textContent.startsWith('Last shot')", 5, TRUE).await;

    // Switched off: no bar.
    switch_tethering(s).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
}
