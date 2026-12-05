//! The UI test: the real Shotseer app, real input, one session, named steps (see e2e/README.md).
//!
//!     cargo xtask e2e            # Windows (from WSL/Windows) or macOS, whichever this is
//!     cargo xtask e2e --linux    # Linux, in an OrbStack/Docker container
//!
//! Each step is an `async fn(&mut Ctx)` in its area's file (`ui/<area>.rs`), listed in that file's
//! `steps`; [`ui`] runs the areas in order, so streams add steps without editing the same lines. Steps use only [`Session`]: real clicks/keys (`click`, `double_click`,
//! `press`, `press_on`, `drag`, `hover`), page queries (`js`, `wait_js`), screenshots (`shot`) and
//! paths as the app sees them (`s.app(&["Photos"])`), so they run unchanged on every platform.
//! A step that reproduces an open bug runs under `xfail!(c, "R13", step, recover)`.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "the UI test: a panic is how a step fails")]

mod a11y;
mod ai;
mod aiedit;
mod card;
mod cull;
mod data;
mod develop;
mod find;
mod histogram;
mod import;
mod library;
mod look;
mod map;
mod marks;
mod media;
mod onboard;
mod publish;
mod selection;
mod site;
mod tether;
mod tools;

use serde_json::{Value, json};
use shotseer_e2e::{Session, step};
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
    /// Stream PUBLISH: the fake Nexxara the Publish sheet signs in to and uploads to (loopback).
    nexxara: shotseer::publish::fake::FakeNexxara,
}

use shotseer::testkit::downloads::{OFFLINE, Serve, Site, write_feed};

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
    // Two TLS providers are linked in (shotseer's ring, fantoccini's aws-lc-rs): rustls needs one chosen.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let Some(mut route) = shotseer_e2e::prepare() else { return };
    let (old, arws) = old_dump(&route.run, &route.card_src());
    // stream ONBOARD: components come from a local fake site, never the network.
    let site = Site::start();
    let feed = route.run.join("components-feed.json");
    write_feed(&feed, &feed_rows(&site));
    let card_b = second_card(&route.dir, &route.card_src());
    let nexxara = shotseer::publish::fake::FakeNexxara::start();
    // Insert the fixture card (removed again when the test ends, however it ends).
    route.mount_card();
    tools::tools_file(&route);
    // Stream AUTOFACE: every photo's person matte (develop::matte) is this one, so the Edit view's
    // GPU path is checked against the Rust renderer on every route (Vision makes real ones on a Mac):
    // a person down the left 28/64 of the frame, the surroundings dark in the top half, lit below;
    // the person bright in the bottom third (the lift adapts there: matte::tame, stream MATTEEDGE).
    let (mw, mh) = (64u32, 48u32);
    let matte = shotseer::develop::matte::Matte {
        w: mw,
        h: mh,
        data: (0..mw * mh).map(|i| if i % mw < 28 { 255 } else { 0 }).collect(),
        dark: (0..mw * mh).map(|i| if i / mw < mh / 2 { 255 } else { 0 }).collect(),
        bright: (0..mw * mh).map(|i| if i / mw >= mh * 2 / 3 { 230 } else { 0 }).collect(),
        guide: None,
    };
    std::fs::write(route.run.join("person-matte.png"), matte.png().expect("a matte PNG")).expect("person-matte.png");
    // Fresh, isolated state: no settings file → first-run sheet; only the test card is seen.
    let env = [
        ("SHOTSEER_CONFIG", route.app(&["settings.json"])),
        ("SHOTSEER_CARD_ROOTS", route.card_root.clone()),
        ("SHOTSEER_DEFAULT_PHOTOS", route.app(&["Photos"])),
        ("SHOTSEER_DEFAULT_VIDEOS", route.app(&["Videos"])),
        ("SHOTSEER_DEFAULT_PHOTOS_BACKUP", route.app(&["Backup", "Photos"])),
        ("SHOTSEER_DUMP_ROOTS", route.app(&["Old"])),
        // Analysis takes at least this long per photo on a day's first visit: R9's step marks mid-analysis.
        ("SHOTSEER_TEST_CULL_DELAY_MS", "2500".to_string()),
        // Stream C1: FTP on a loopback port the OS picks, with this login, while the Settings switch is on.
        ("SHOTSEER_TEST_TETHER", format!("0:camera:{TETHER_PASSWORD}")),
        // stream ONBOARD: the components list from the local site; a stall gives up after 2 s; while
        // `fail-boot` exists, starting fails (the "couldn't start" screen).
        ("SHOTSEER_TEST_COMPONENTS", route.app(&["components-feed.json"])),
        // Downloads go to a scratch folder on every route (never the user's components).
        ("SHOTSEER_COMPONENTS", route.app(&["components"])),
        ("SHOTSEER_TEST_STALL_SECS", "2".to_string()),
        ("SHOTSEER_TEST_FAIL_BOOT", route.app(&["fail-boot"])),
        // Stream SAFE-CARD: while this file exists, each file an import lands waits its milliseconds.
        ("SHOTSEER_TEST_IMPORT_PAUSE", route.app(&["import-pause"])),
        // Stream TOOLS: the fake tool (the CLI's hidden `tools fake`), never a real tool or the network.
        ("SHOTSEER_TEST_TOOLS", route.app(&["tools.json"])),
        // Stream G2 (G-X5): clips are indexed with a colour-only stand-in for the AI (red reads as "sunset").
        ("SHOTSEER_TEST_CLIP_FRAMES", "1".to_string()),
        // Stream G2: a drag out of the window writes what it would carry here instead of an OS drag.
        ("SHOTSEER_TEST_DRAG", route.app(&["dragged.txt"])),
        // Stream PUBLISH: Nexxara is the fake on loopback; the sign-in goes to a scratch file, never the keychain.
        ("SHOTSEER_TEST_NEXXARA", nexxara.url.clone()),
        ("SHOTSEER_TEST_KEYCHAIN", route.app(&["publish-secrets.json"])),
        ("SHOTSEER_TEST_MATTE", route.app(&["person-matte.png"])),
    ];
    let s = Session::launch(route, &env).await;
    let mut c = Ctx { s, day: String::new(), year: String::new(), old, arws, card_b, site, feed, nexxara };

    // The areas in run order (each area's steps are in its own file, tests/ui/<area>.rs).
    onboard::start(&mut c).await;
    site::before_import(&mut c).await; // the website's screenshots, opt-in
    import::steps(&mut c).await;
    site::steps(&mut c).await;
    onboard::components(&mut c).await;
    library::steps(&mut c).await;
    develop::steps(&mut c).await;
    histogram::steps(&mut c).await; // the histogram window
    aiedit::steps(&mut c).await; // stream AIEDIT: subjects and suggested edits
    media::steps(&mut c).await;
    marks::steps(&mut c).await;
    ai::steps(&mut c).await;
    selection::steps(&mut c).await;
    tether::steps(&mut c).await;
    look::steps(&mut c).await;
    a11y::steps(&mut c).await; // stream F
    data::steps(&mut c).await;
    find::steps(&mut c).await; // stream G: search, collections, the photo menu
    card::steps(&mut c).await;
    tools::steps(&mut c).await;
    publish::steps(&mut c).await;
    cull::steps(&mut c).await; // stream E
    map::steps(&mut c).await; // stream MAP: the map, place names and tagging
    onboard::recovery(&mut c).await;
    c.s.finish().await;
}

// ---------- fixtures and helpers the areas share ----------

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
/// card A's first RAW+JPEG with extra bytes), a voice memo and a Sony proxy clip, which Shotseer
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

/// The photo library's days as the Library lists them (`library_days`; its last card is the last).
async fn photo_days(s: &Session) -> Vec<Value> {
    let root = s.app(&["Photos"]);
    let days = s.js(&format!("return await window.__TAURI__.core.invoke('library_days', {{root: {}}})", json!(root))).await;
    days.as_array().cloned().unwrap_or_else(|| panic!("library_days: {days}"))
}

/// Open a photo day's grid straight from a deep link (no Library page, no day card): `pick` chooses it
/// from the days as listed. Returns its folder as the app sees it.
async fn open_photo_day(s: &Session, pick: impl Fn(&[Value]) -> Option<&Value>) -> String {
    let days = photo_days(s).await;
    let d = pick(&days).unwrap_or_else(|| panic!("no such day among {} days", days.len()));
    let path = d["path"].as_str().unwrap().to_string();
    s.open(&path, "grid").await;
    path
}

/// The last day in the photo library (the Library's last card), its grid open.
async fn open_last_day(s: &Session) -> String {
    open_photo_day(s, |d| d.last()).await
}

/// Tile `k` of the day on screen, opened straight in `view` ("loupe", "edit") by its file: no
/// double-click, no D. Returns its path as the app sees it.
async fn open_tile(s: &Session, k: usize, view: &str) -> String {
    let p = s.js(&format!("return document.querySelectorAll('#main .tile')[{k}]?.dataset.key ?? null")).await;
    let p = p.as_str().unwrap_or_else(|| panic!("no tile {k}")).to_string();
    s.open(&p, view).await;
    p
}

/// An imported file in the run's libraries (Photos, then Videos) by its file name, here.
fn lib_path(s: &Session, name: &str) -> PathBuf {
    ["Photos", "Videos"]
        .iter()
        .flat_map(|l| walk_files(&s.run().join(l)))
        .find(|p| p.file_name().is_some_and(|n| n == name) && !p.components().any(|c| c.as_os_str() == ".shotseer"))
        .unwrap_or_else(|| panic!("{name} imported"))
}

/// The same file as the app sees it: what a deep link (`s.open(…)`) takes.
fn lib_file(s: &Session, name: &str) -> String {
    let f = lib_path(s, name);
    let rel: Vec<String> = f.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    s.app(&rel.iter().map(String::as_str).collect::<Vec<_>>())
}

/// A grid tile by its name (the shot's file stem), as a page expression.
fn cull_tile(name: &str) -> String {
    format!("[...document.querySelectorAll('#main .tile')].find(e => e.querySelector('.name')?.textContent === {})", json!(name))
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

/// A photo's bytes with every EXIF date-time in them set to `time` ("YYYY:MM:DD HH:MM:SS").
fn with_shot_time(bytes: &[u8], time: &str) -> Vec<u8> {
    let mut b = bytes.to_vec();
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
            b[i..i + 19].copy_from_slice(time.as_bytes());
            found += 1;
        }
    }
    assert!(found > 0, "no EXIF time");
    b
}

const TRUE: fn(&Value) -> bool = |v| v == &json!(true);

/// Settings, already open, shows one category: chosen in its sidebar as a person would (`general`,
/// `library`, `develop`, `watermarks`, `culling`, `people`, `tether`, `phone`, `updates`… in lib/settingsTabs.ts).
async fn settings_tab(s: &Session, tab: &str) {
    s.click(&format!("#settings-tab-{tab}")).await;
    s.wait_js(&format!("document.querySelector('#settings-panel-{tab}')?.hidden"), 5, |v| v == &json!(false)).await;
}

/// Settings (Ctrl/⌘+,) at one category.
async fn settings_at(s: &Session, tab: &str) {
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    settings_tab(s, tab).await;
}

/// The day on screen has its analysis in (bursts known: All collapses them, so its tiles change then).
const ANALYSED: &str = "!document.querySelector('#main .toolbar').textContent.includes('Analysing')";

const TETHER_PASSWORD: &str = "e2e-secret";
