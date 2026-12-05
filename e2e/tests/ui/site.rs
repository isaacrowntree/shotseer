//! The website's screenshots (site/img, CLAUDE.md › Website): clean views of the fixture in the dark theme,
//! transient bars and toasts hidden. Opt-in: only with `SIFTSHOT_E2E_SITE=1`, as `site-*.png` in the run's
//! shots folder. They leave marks behind, so a site run names its steps. `cargo xtask site-shots` runs them on
//! a fixture card of real photographs (e2e/site-photos.json) and converts the shots; by hand, on the synthetic one:
//!   SIFTSHOT_E2E_SITE=1 SIFTSHOT_E2E_STEPS=first_run,site_import,import_preview,import_run,site_day,site_compare,site_edit,site_export,site_search,site_tether \
//!     cargo xtask e2e --linux

use super::*;

/// Before the card is imported (the import view with everything new).
pub(super) async fn before_import(mut c: &mut Ctx) {
    if std::env::var_os("SIFTSHOT_E2E_SITE").is_none() {
        return;
    }
    step!(c, site_import);
}

/// After the import: the library, a burst compared, Edit, Export, search.
pub(super) async fn steps(mut c: &mut Ctx) {
    if std::env::var_os("SIFTSHOT_E2E_SITE").is_none() {
        return;
    }
    step!(c, site_day);
    step!(c, site_compare);
    step!(c, site_edit);
    step!(c, site_export);
    step!(c, site_search);
    step!(c, site_tether); // last: it adds today's day, which the steps above would open instead
}

/// Dark theme, nothing transient on screen, a moment to settle, then the shot.
async fn clean_shot(s: &Session, name: &str) {
    s.js("document.documentElement.dataset.theme = 'dark'; \
          if (!document.querySelector('#site-shot')) { const st = document.createElement('style'); st.id = 'site-shot'; \
          st.textContent = '.toast, .moment, .health { display: none !important; } * { caret-color: transparent !important; }'; document.head.append(st); } \
          document.activeElement?.blur?.(); return 1")
        .await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    s.shot(name).await;
    // Left as found: the next steps wait on the very toasts and moments hidden here.
    s.js("document.querySelector('#site-shot')?.remove(); delete document.documentElement.dataset.theme; return 1").await;
}

async fn site_import(c: &mut Ctx) {
    let s = &c.s;
    let card = s.route.card_label();
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 20, |v| v == &json!(card)).await;
    s.wait_js("document.querySelector('#import-btn')?.textContent", 60, |v| v.as_str().is_some_and(|t| t.starts_with("Import "))).await;
    clean_shot(s, "site-import").await;
}

/// The day: analysed, a few picks and stars, the best of a burst on top.
async fn site_day(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
    s.wait_js(ANALYSED, 60, TRUE).await;
    for (k, key) in [(0, "p"), (3, "p"), (6, "p"), (3, "4"), (6, "5"), (9, "x")] {
        let t = tag(s, &format!("document.querySelectorAll('#main .tile')[{k}]"), &format!("site-tile-{k}")).await;
        s.press_on(&t, key).await;
    }
    s.press("Escape").await;
    clean_shot(s, "site-day").await;
}

/// Two frames side by side (C).
async fn site_compare(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
    let a = tag(s, "document.querySelectorAll('#main .tile')[0]", "site-cmp-a").await;
    let b = tag(s, "document.querySelectorAll('#main .tile')[1]", "site-cmp-b").await;
    s.click(&a).await;
    s.click_with("Shift", &b).await;
    s.press("c").await;
    s.wait_js(
        "document.querySelectorAll('img').length > 1 && !!document.querySelector('#viewer, .compare, [data-view=compare]')",
        10,
        TRUE,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    clean_shot(s, "site-compare").await;
    s.press("Escape").await;
}

/// Edit with the histogram (the synthetic photos band under strong edits: shown as they are).
async fn site_edit(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
    open_tile(s, 2, "edit").await;
    s.wait_js("document.querySelector('#histogram')?.dataset.mean ?? null", 15, |v| v.is_string()).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    clean_shot(s, "site-edit").await;
}

/// The Export sheet over Edit.
async fn site_export(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
    open_tile(s, 2, "edit").await;
    s.press("Mod+Shift+e").await;
    s.wait_js("!!document.querySelector('dialog[open]')", 10, TRUE).await;
    clean_shot(s, "site-export").await;
    s.press("Escape").await;
}

/// A search that reads filters and words: picks, by the day's name.
async fn site_search(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
    super::find::search_for(s, "fiesta").await;
    s.wait_js("document.querySelector('#search-count')?.textContent", 20, Value::is_string).await;
    clean_shot(s, "site-search").await;
}

/// Tethered: the camera's FTP transfer connected and eight frames arrived, a few seconds apart, in
/// today's day, with the tether bar over it.
async fn site_tether(c: &mut Ctx) {
    let s = &c.s;
    super::tether::switch_tethering(s).await;
    let waiting = super::tether::tether_state(s, "waiting").await;
    let port: u16 = waiting.rsplit(':').next().unwrap().trim().parse().unwrap_or_else(|_| panic!("the bar shows the port: {waiting}"));
    let mut cam = super::tether::Camera::connect(port);
    cam.cmd("USER camera");
    assert!(cam.cmd(&format!("PASS {TETHER_PASSWORD}")).starts_with("230"));
    assert!(cam.cmd("TYPE I").starts_with("200"));
    let start = chrono::Local::now() - chrono::Duration::minutes(4);
    let frames: Vec<&PathBuf> = c.arws.iter().rev().take(8).rev().collect();
    for (k, arw) in frames.iter().enumerate() {
        let time = (start + chrono::Duration::seconds(k as i64 * 25)).format("%Y:%m:%d %H:%M:%S").to_string();
        cam.stor(&format!("DSC{:05}.ARW", 9900 + k), &with_shot_time(&std::fs::read(arw).unwrap(), &time));
    }
    s.wait_js("document.querySelector('#tether-last')?.textContent.startsWith('Last shot')", 60, TRUE).await;
    let photos = s.run().join("Photos");
    // Filed into the library (uploads wait in .siftshot/tether first).
    let filed = || {
        walk_files(&photos)
            .iter()
            .filter(|p| !p.components().any(|c| c.as_os_str() == ".siftshot"))
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("DSC099")))
            .count()
    };
    wait_for(90, || filed() >= frames.len()).await;
    // Today's day, wherever the list puts it: the one that isn't the card's.
    let card_day = c.day.clone();
    let today = |d: &Value| !d["path"].as_str().unwrap_or_default().contains(&card_day);
    let start = Instant::now();
    while !photo_days(s).await.iter().any(today) {
        assert!(start.elapsed() < Duration::from_secs(30), "today's day isn't listed");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    open_photo_day(s, |d| d.iter().find(|d| today(d))).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 30, |v| v.as_u64() == Some(frames.len() as u64)).await;
    s.wait_js(ANALYSED, 90, TRUE).await;
    s.wait_js("document.querySelector('#tether-status')?.dataset.state", 20, |v| v == &json!("connected")).await;
    s.wait_js("[...document.querySelectorAll('#main .tile img')].every(i => i.complete && i.naturalWidth > 0)", 30, TRUE).await;
    clean_shot(s, "site-tether").await;
    assert!(cam.cmd("QUIT").starts_with("221"));
    super::tether::switch_tethering(s).await;
}
