//! Keeping data safe (stream SAFE-DATA): renaming days, rejects to the Trash, Tidy up.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, rename_day);
    step!(c, rejects_to_trash_and_back);
    step!(c, rejects_to_trash_from_the_library);
    step!(c, tidy_up);
}

/// J10-01: a day is renamed in the app: the folder keeps its date and takes the name, and the
/// library's records follow it.
async fn rename_day(c: &mut Ctx) {
    let s = &c.s;
    open_last_day(s).await;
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
/// Bin, and Put back brings them back (with their flag). The day's button is there in every filter.
async fn rejects_to_trash_and_back(c: &mut Ctx) {
    let s = &c.s;
    let files = |s: &Session| -> usize {
        let p = s.run().join("Photos");
        walk_files(&p).into_iter().filter(|f| !f.components().any(|c| c.as_os_str() == ".siftshot")).count()
    };
    // The renamed day reloads under its new folder: its tiles are drawn again first.
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.press_on(".tile", "x").await;
    s.wait_js("document.querySelector('.tile').classList.contains('rejected')", 5, TRUE).await;
    let before = settled(s, files).await; // the flag's sidecar is written just after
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
}

/// Rejects to the Trash from anywhere: the library home's button takes every day's rejects (the one
/// put back above is still a reject), with the same confirm and Put back.
async fn rejects_to_trash_from_the_library(c: &mut Ctx) {
    let s = &c.s;
    let files = |s: &Session| -> usize {
        let p = s.run().join("Photos");
        walk_files(&p).into_iter().filter(|f| !f.components().any(|c| c.as_os_str() == ".siftshot")).count()
    };
    let before = settled(s, files).await;
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.click("#library-trash-rejects").await;
    let title = s
        .wait_js("document.querySelector('#confirm')?.open && document.querySelector('#confirm h1')?.textContent", 10, Value::is_string)
        .await;
    // Earlier areas may have rejected more (Compare's keep-only-this): at least this one.
    assert!(
        title.as_str().is_some_and(|t| t.starts_with("Move ") && t.contains("reject")),
        "the confirm counts the library's rejects: {title}"
    );
    s.click("#confirm button[value=go]").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.contains("Put back"))).await;
    assert!(files(s) < before, "the reject's files went to the Trash");
    s.click("#toast button").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 20, |v| v.as_str().is_some_and(|t| t.starts_with("Put back"))).await;
    assert_eq!(files(s), before, "Put back restored every file");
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
    // Stream G (J9-10): the header says what happened (not "No camera folders found"), and the
    // photos can be seen where they are now.
    let meta = s.js("return document.querySelector('#tidy-meta').textContent").await;
    assert!(meta.as_str().unwrap().starts_with("Done: 3 files moved into"), "{meta}");
    assert_eq!(s.js("return !!document.querySelector('#tidy-show')").await, json!(true), "Show in library");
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

/// A count of files once it stops changing (sidecars land a moment after a mark).
async fn settled(s: &Session, count: impl Fn(&Session) -> usize) -> usize {
    let mut n = count(s);
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let m = count(s);
        if m == n {
            return n;
        }
        n = m;
    }
    n
}
