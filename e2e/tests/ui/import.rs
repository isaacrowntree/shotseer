//! Importing a card: preview, run, and importing again finds nothing new.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, import_preview);
    step!(c, import_run);
    step!(c, import_again_nothing_new);
}

fn count_files(root: &Path) -> usize {
    walk_files(root).iter().filter(|p| !p.strip_prefix(root).unwrap().components().any(|c| c.as_os_str() == ".siftshot")).count()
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
    // Safelight: the import ends on a Moment card (headline, numbers, next steps) in the import view.
    s.wait_js("!!document.querySelector('#import-moment')", 120, TRUE).await;
    s.shot("04-done").await;
    let stats = s
        .js("return [...document.querySelectorAll('#import-moment .stat')].map(d => d.querySelector('dd').textContent.trim() + ' ' + d.querySelector('dt').textContent.trim())")
        .await;
    let stats: Vec<String> = serde_json::from_value(stats).unwrap();
    for want in ["15 photos", "3 clips", "30 backed up"] {
        assert!(stats.iter().any(|s| s == want), "{want} in {stats:?} (D10)");
    }
    assert!(stats.iter().any(|s| s.ends_with("verified")), "checksums verified: {stats:?}");
    // Every day the import filled is listed, each opening in the library (J2-11): one photo day, one clip day.
    let days = s.js("return [...document.querySelectorAll('#imported-days li button')].map(b => b.textContent)").await;
    assert_eq!(days.as_array().map(Vec::len), Some(2), "{days}");
    // The Moment closes (Esc); then the Import button is back for what's left (J2-02): the unticked photo.
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#import-moment')", 5, TRUE).await;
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
