//! Marks, cull and the day view's data (stream A1: R5–R7, R9, R15, R16, R18–R21).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, rate_a_clip);
    step!(c, mark_during_slow_analysis);
    step!(c, picks_filter_counts_flags_only);
    step!(c, next_day_resets_filter);
    step!(c, automatic_verdict_is_not_a_reject);
    step!(c, unreadable_day_is_not_cached);
    step!(c, tether_batch_keeps_scroll_and_marks);
    step!(c, mark_from_month_view);
    step!(c, export_right_after_a_drag);
    step!(c, month_filter_shows_picks_and_steps_through_them); // stream DESKUI
}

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
    let state = s.run().join("Videos").join(".shotseer");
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
    // The counts read as one line: a page-wide `.progress` rule once laid them out as a grid, one word per row.
    let rows = s.js("const e = document.querySelector('#day-counts'), cs = getComputedStyle(e), lh = parseFloat(cs.lineHeight) || 1.5 * parseFloat(cs.fontSize); return cs.display !== 'grid' && e.getBoundingClientRect().height < 1.8 * lh").await;
    assert_eq!(rows, json!(true), "the day's counts are on one line");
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
    s.wait_js(ANALYSED, 60, TRUE).await;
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
    // Each new shot taken later than the rest (stream E: a copy with the same shot time would be a
    // burst with its original, one tile).
    let add = |name: &str, minute: u32| {
        let last = walk_files(&dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "ARW")).max().unwrap();
        for ext in ["ARW", "JPG"] {
            let b = with_shot_time(
                &std::fs::read(last.with_extension(ext)).unwrap(),
                &format!("{}:{}:{} 23:{minute:02}:00", &c.day[..4], &c.day[5..7], &c.day[8..10]),
            );
            std::fs::write(dir.join(format!("{name}.{ext}")), b).unwrap();
        }
    };
    add("DSC99901", 1);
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
    add("DSC99902", 2);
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
    // Stream F: the month view's own button (keyboard and screen readers reach it; the label in the
    // summary is only a mouse shortcut); Enter on the summary opens the month first if it's closed.
    let summary = format!(".tree summary[data-month=\"{}\"]", &c.day[..7]);
    if s.js(&format!("return document.querySelector('{summary}').parentElement.open")).await != json!(true) {
        s.press_on(&summary, "Enter").await;
    }
    s.click(&format!(".tree [data-month-all=\"{}\"]", &c.day[..7])).await;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("November"))).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.press_on("#main .tile", "Enter").await;
    s.wait_js("!!document.querySelector('#viewer')", 10, TRUE).await;
    let flags = s.run().join("Photos").join(".shotseer").join("flags.json");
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
    s.wait_js("!!document.querySelector('#viewer-canvas') && !document.querySelector('.develop').inert", 20, TRUE).await;
    let exposure = tag(s, "document.querySelector('#slider-exposure')", "exposure-r5").await;
    let view = s.js("return document.querySelector('#viewer-canvas').dataset.path").await;
    let before = s.js(&format!("return (await window.__TAURI__.core.invoke('get_edit', {{path: {view}}})).exposure")).await;
    let ex_dir = s.run().join("Exports");
    let jpgs = || walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect::<Vec<_>>();
    let had = jpgs();
    s.drag(&exposure, (0.5, 0.5), (60.0, 0.0)).await;
    // Stream D: Export opens the Export sheet (the drag is saved before it opens).
    s.click("#develop-export").await;
    s.wait_js("!!document.querySelector('dialog#export[open]')", 10, TRUE).await;
    s.click("#export-what-current").await;
    s.click("#export-preset-full").await;
    s.click("#export-go").await;
    s.wait_js(
        "(() => { const r = document.querySelector('#export-result'); return !!r && r.textContent.includes('1 photo exported'); })()",
        60,
        TRUE,
    )
    .await;
    s.click("#export-close").await;
    s.wait_js("!document.querySelector('dialog#export')", 5, TRUE).await;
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

/// Stream DESKUI: the month view has the day view's Show toolbar. Picks shows only picks, and the loupe
/// opened from it steps through those alone (next and previous); All again shows the month.
async fn month_filter_shows_picks_and_steps_through_them(c: &mut Ctx) {
    let s = &c.s;
    s.wait_js("document.querySelector('#main .toolbar h1')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("November"))).await;
    s.wait_js("!!document.querySelector('#main .toolbar [data-filter=picks]')", 5, TRUE).await;
    let count = "document.querySelectorAll('#main .tile').length";
    let all = s.wait_js(count, 20, |v| v.as_u64().unwrap_or(0) > 4).await.as_u64().unwrap();
    // Two picks, in the grid.
    let a = tag(s, "document.querySelectorAll('#main .tile')[1]", "month-a").await;
    let b = tag(s, "document.querySelectorAll('#main .tile')[3]", "month-b").await;
    for t in [&a, &b] {
        s.click(t).await;
        s.press("p").await;
        s.wait_js(&format!("document.querySelector('{t}').classList.contains('flag-pick')"), 5, TRUE).await;
    }
    let keys = s.js(&format!("return [document.querySelector('{a}').dataset.key, document.querySelector('{b}').dataset.key]")).await;
    s.click("#main [data-filter=picks]").await;
    let n = s.wait_js(count, 5, |v| v.as_u64().is_some_and(|n| n >= 2 && n < all)).await.as_u64().unwrap();
    let only = s.js("return [...document.querySelectorAll('#main .tile')].every(t => t.classList.contains('flag-pick'))").await;
    assert_eq!(only, json!(true), "Picks shows picks only");
    let shown = s.js("return [...document.querySelectorAll('#main .tile')].map(t => t.dataset.key)").await;
    for k in keys.as_array().unwrap() {
        assert!(shown.as_array().unwrap().contains(k), "{k} is among the picks shown: {shown}");
    }
    s.shot("19b-month-picks").await;
    // The loupe steps through the picks alone.
    s.press_on("#main .tile", "Enter").await;
    let title = "document.querySelector('#viewer-title')?.textContent";
    s.wait_js(title, 10, |v| v.as_str().is_some_and(|t| t.contains(&format!("1 of {n}")))).await;
    for i in 2..=n {
        s.press("ArrowRight").await;
        s.wait_js(title, 5, |v| v.as_str().is_some_and(|t| t.contains(&format!("{i} of {n}")))).await;
        s.wait_js("!!document.querySelector('#viewer-marks .flag.pick')", 5, TRUE).await;
    }
    s.press("ArrowLeft").await;
    s.wait_js(title, 5, |v| v.as_str().is_some_and(|t| t.contains(&format!("{} of {n}", n - 1)))).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    // All again, the two picks cleared.
    s.click("#main [data-filter=all]").await;
    s.wait_js(count, 5, |v| v.as_u64() == Some(all)).await;
    for (i, k) in keys.as_array().unwrap().iter().enumerate() {
        // The tiles were drawn again when All came back: found by their photo.
        let t = tag(s, &format!("[...document.querySelectorAll('#main .tile')].find(t => t.dataset.key === {k})"), &format!("month-u{i}"))
            .await;
        let t = &t;
        s.click(t).await;
        s.press("u").await;
        s.wait_js(&format!("!document.querySelector('{t}').classList.contains('flag-pick')"), 5, TRUE).await;
    }
}
