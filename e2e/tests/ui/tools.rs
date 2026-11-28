//! Tools (stream TOOLS, ADR 0021): the panel built from a tool's parameter schema, presets,
//! before/after in the loupe, a run over the selection with progress and Cancel, outputs next to
//! their originals with the tool recorded, the note for a tool that can't run here, and a clip tool
//! (like focalcut) run over the day's picked clips: one timeline file for all of them, listed with
//! Show in folder and under "Made from this". The tools are Siftshot's own fake tool (`siftshot-cli
//! tools fake`, listed by SIFTSHOT_TEST_TOOLS): no network, no models.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, tools_panel_from_schema);
    step!(c, tool_preview_before_after);
    step!(c, tool_run_cancel);
    step!(c, tool_output_next_to_original);
    step!(c, tool_cant_run_here);
    step!(c, tool_timeline_of_picked_clips);
}

/// The test's tools file (written before the app starts): the fake tool, slow enough to cancel, and
/// one that says it can't run on this computer.
pub(super) fn tools_file(route: &siftshot_e2e::Route) -> PathBuf {
    let win = route.platform == siftshot_e2e::Platform::Windows;
    let cli = format!("{}{}{}", route.dir_app, if win { "\\" } else { "/" }, if win { "siftshot-cli.exe" } else { "siftshot-cli" });
    let f = route.run.join("tools.json");
    let list = json!([
        { "id": "fake-tool", "command": [cli, "tools", "fake"], "env": { "SIFTSHOT_FAKE_TOOL": "slow=1500" } },
        { "id": "fake-nohw", "command": [cli, "tools", "fake"], "env": { "SIFTSHOT_FAKE_TOOL": "nohw" } },
        { "id": "fake-timeline", "command": [cli, "tools", "fake"], "env": { "SIFTSHOT_FAKE_TOOL": "timeline,slow=300" } },
    ]);
    std::fs::create_dir_all(&route.run).unwrap();
    std::fs::write(&f, list.to_string()).unwrap();
    f
}

/// Every file under the photo library, outside `.siftshot`.
fn library_files(c: &Ctx) -> Vec<PathBuf> {
    walk_files(&c.s.run().join("Photos")).into_iter().filter(|p| !p.components().any(|x| x.as_os_str() == ".siftshot")).collect()
}

/// From wherever the run is: the photo library's last day, its first photo in the loupe, Tools open.
async fn tools_panel_from_schema(c: &mut Ctx) {
    let s = &c.s;
    for _ in 0..3 {
        s.press("Escape").await;
    }
    s.click("#libraries li:first-child button").await;
    s.wait_js("document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.click(".day-card:last-of-type").await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    s.wait_js("!document.querySelector('#main .toolbar').textContent.includes('Analysing')", 30, TRUE).await;
    s.press_on("#main .tile", "Enter").await;
    s.wait_js("!!document.querySelector('#viewer-img')", 10, TRUE).await;
    s.click("#tools-toggle").await;
    s.wait_js("!!document.querySelector('#tools-panel #tool-pick')", 20, TRUE).await;
    s.js("const p = document.querySelector('#tool-pick'); p.value = 'fake-tool'; p.dispatchEvent(new Event('change', {bubbles: true})); return 1").await;
    // One control per schema property, of the kind its type asks for.
    let controls = s
        .wait_js(
            "[...document.querySelectorAll('#tools-panel [data-param]')].map(e => e.dataset.param + ':' + (e.type || e.tagName.toLowerCase()))",
            10,
            |v| v.as_array().is_some_and(|a| a.len() == 4),
        )
        .await;
    assert_eq!(controls, json!(["brightness:range", "invert:checkbox", "tint:select-one", "note:text"]));
    let slider = s.js("const r = document.querySelector('[data-param=brightness]'); return [r.min, r.max, r.value]").await;
    assert_eq!(slider, json!(["-100", "100", "30"]), "range and default from the schema");
    s.shot("20-tools-panel").await;
}

/// Preview shows the tool's result over the photo; `\` flips to before and back; a preset sets its values.
async fn tool_preview_before_after(c: &mut Ctx) {
    let s = &c.s;
    s.js("const r = document.querySelector('[data-param=brightness]'); r.value = '70'; r.dispatchEvent(new Event('input', {bubbles: true})); return 1").await;
    s.click("#tool-preview").await;
    s.wait_js("document.querySelector('#viewer-tool-state')?.textContent", 30, |v| v == &json!("Tool preview")).await;
    s.wait_js("document.querySelector('#viewer-img').src.startsWith('data:image/jpeg')", 5, TRUE).await;
    s.shot("20a-tool-preview").await;
    s.press("\\").await;
    s.wait_js("document.querySelector('#viewer-tool-state')?.textContent", 5, |v| v == &json!("Before")).await;
    assert_eq!(s.js("return document.querySelector('#viewer-img').src.startsWith('data:')").await, json!(false));
    s.press("\\").await;
    s.wait_js("document.querySelector('#viewer-tool-state')?.textContent", 5, |v| v == &json!("Tool preview")).await;
    let negative =
        tag(s, "[...document.querySelectorAll('#tools-panel .presets button')].find(b => b.textContent === 'Negative')", "preset-negative")
            .await;
    s.click(&negative).await;
    s.wait_js("[document.querySelector('[data-param=invert]').checked, document.querySelector('[data-param=brightness]').value]", 5, |v| {
        v == &json!([true, "0"])
    })
    .await;
    assert_eq!(s.js(&format!("return document.querySelector('{negative}').getAttribute('aria-pressed')")).await, json!("true"));
}

/// A run over the whole selection shows progress; Cancel stops it after the photo in hand, and the
/// tool leaves nothing partial in the day.
async fn tool_run_cancel(c: &mut Ctx) {
    let s = &c.s;
    s.press("Escape").await; // Tools stays open for next time; back to the grid
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    s.press_on("#main .tile", "Mod+a").await;
    s.wait_js("document.querySelectorAll('#main .tile.selected').length", 5, |v| v.as_u64().unwrap_or(0) > 2).await;
    s.press("Enter").await;
    s.wait_js("document.querySelector('#tool-run')?.textContent", 20, |v| {
        v.as_str().is_some_and(|t| t.starts_with("Run on ") && t.ends_with(" photos"))
    })
    .await;
    s.click("#tool-run").await;
    s.wait_js("document.querySelector('#tool-progress')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains(" of "))).await;
    s.click("#tool-cancel").await;
    let said = s
        .wait_js("document.querySelector('#tool-result')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.starts_with("Cancelled")))
        .await;
    println!("tools: {said}");
    let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
    let leftovers: Vec<String> = library_files(c).iter().map(name).filter(|n| n.contains(".part") || n.starts_with(".fake-tool")).collect();
    assert!(leftovers.is_empty(), "nothing partial left in the library: {leftovers:?}");
    // Whatever finished before the cancel is a whole photo; it's removed again for the next step.
    for p in library_files(c).into_iter().filter(|p| name(p).contains("_fake")) {
        assert!(image_ok(&p), "{} is a whole JPEG", p.display());
        let _ = std::fs::remove_file(&p);
    }
}

fn image_ok(p: &Path) -> bool {
    std::fs::read(p).is_ok_and(|b| b.len() > 1000 && b.starts_with(&[0xFF, 0xD8]) && b.ends_with(&[0xFF, 0xD9]))
}

/// One photo: the new photo appears right after its original with the tool's name on it, and the
/// library records which tool and settings made it.
async fn tool_output_next_to_original(c: &mut Ctx) {
    let s = &c.s;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    s.click("#main .tile").await; // just this one
    s.press("Enter").await;
    let name = s.wait_js("document.querySelector('#viewer-title')?.textContent", 10, Value::is_string).await;
    let original = name.as_str().unwrap().split_whitespace().next().unwrap().to_string();
    s.wait_js("document.querySelector('#tool-run')?.textContent", 10, |v| v == &json!("Run on this photo")).await;
    s.click("#tool-run").await;
    s.wait_js("document.querySelector('#tool-result')?.textContent", 60, |v| v == &json!("Made 1 photo.")).await;
    // The day reloaded: the output is stacked with its original (stream E, ADR 0019): one tile
    // saying so; S opens the stack and the output is the next shot, with the tool's chip.
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    let tile =
        format!("[...document.querySelectorAll('#main .tile')].find(e => e.querySelector('.name')?.textContent === {})", json!(original));
    s.wait_js(&format!("{tile}?.querySelector('.stack')?.textContent"), 20, |v| v == &json!("Edits ×2")).await;
    assert_eq!(
        s.js(&format!(
            "return [...document.querySelectorAll('#main .tile .name')].some(e => e.textContent === {})",
            json!(format!("{original}_fake"))
        ))
        .await,
        json!(false),
        "the output is inside the closed stack"
    );
    let t = tag(s, &tile, "tool-original").await;
    s.press_on(&t, "s").await;
    let next = s
        .wait_js(
            &format!(
                "(() => {{ const t = [...document.querySelectorAll('#main .tile')]; const i = t.findIndex(e => e.querySelector('.name')?.textContent === {}); return i >= 0 && t[i + 1] ? [t[i + 1].querySelector('.name').textContent, t[i + 1].querySelector('.chip.tool')?.dataset.tool ?? null] : null; }})()",
                json!(original)
            ),
            20,
            |v| v.as_array().is_some_and(|a| a[1] == json!("fake-tool")),
        )
        .await;
    assert_eq!(next[0], json!(format!("{original}_fake")));
    s.shot("20b-tool-output").await;
    let tsv = std::fs::read_to_string(s.run().join("Photos").join(".siftshot").join("tool-outputs.tsv")).unwrap();
    let line = tsv
        .lines()
        .find(|l| l.contains(&format!("{original}_fake.JPG")) || l.contains(&format!("{original}_fake.jpg")))
        .unwrap_or_else(|| panic!("recorded: {tsv}"));
    assert!(line.contains(&format!("/{original}.")) && line.contains("fake-tool\t0.1.0") && line.contains("\"invert\":true"), "{line}");
}

/// A tool that can't run on this computer says why, and offers no Run.
async fn tool_cant_run_here(c: &mut Ctx) {
    let s = &c.s;
    s.press_on("#main .tile", "Enter").await;
    s.wait_js("!!document.querySelector('#tool-pick')", 10, TRUE).await;
    s.js("const p = document.querySelector('#tool-pick'); p.value = 'fake-nohw'; p.dispatchEvent(new Event('change', {bubbles: true})); return 1").await;
    let note = s.wait_js("document.querySelector('#tool-hardware')?.textContent", 10, Value::is_string).await;
    assert!(note.as_str().unwrap().contains("imaginary GPU"), "{note}");
    assert_eq!(s.js("return document.querySelector('#tool-run').disabled").await, json!(true));
    s.shot("20c-tool-cant-run").await;
    s.js("const p = document.querySelector('#tool-pick'); p.value = 'fake-tool'; p.dispatchEvent(new Event('change', {bubbles: true})); return 1").await;
    s.click("#tools-toggle").await;
    s.wait_js("!document.querySelector('#tools-panel')", 5, TRUE).await;
    s.press("Escape").await;
}

/// A clip tool over picked clips: the clips' day, two clips picked, the player's Tools panel offers
/// only the clip tool, "Picks (2)", one run makes one timeline file from both (listed with Show in
/// folder, recorded against both clips, under "Made from this"); the photo tools aren't offered.
async fn tool_timeline_of_picked_clips(c: &mut Ctx) {
    let s = &c.s;
    let clip = walk_files(&s.run().join("Videos"))
        .into_iter()
        .find(|p| p.file_name().is_some_and(|n| n == "C2039.MP4"))
        .expect("C2039.MP4 imported");
    let day = clip.parent().unwrap().to_path_buf();
    let rel: Vec<String> = day.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
    s.js(&format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(s.app(&rel)))).await;
    s.wait_js("document.querySelectorAll('#main .tile .video-mark').length", 20, |v| v.as_u64().unwrap_or(0) >= 2).await;
    // Pick the first two clips.
    let tiles = "[...document.querySelectorAll('#main .tile')].filter(t => t.querySelector('.video-mark'))";
    let first = tag(s, &format!("{tiles}[0]"), "clip-a").await;
    let second = tag(s, &format!("{tiles}[1]"), "clip-b").await;
    s.press_on(&first, "p").await;
    s.wait_js(&format!("document.querySelector('{first}').classList.contains('flag-pick')"), 5, TRUE).await;
    s.press_on(&second, "p").await;
    s.wait_js(&format!("document.querySelector('{second}').classList.contains('flag-pick')"), 5, TRUE).await;
    s.press_on(&first, "Enter").await;
    s.wait_js("!!document.querySelector('#viewer .player')", 20, TRUE).await;
    // Tools on a clip: only the clip tool (no choice to make), its scope offers the picks.
    s.click("#tools-toggle").await;
    s.wait_js("document.querySelector('#tools-panel #tool-name')?.textContent", 20, |v| v == &json!("Fake timeline")).await;
    assert_eq!(
        s.js("return !!document.querySelector('#tool-pick') || !!document.querySelector('#tool-preview')").await,
        json!(false),
        "photo tools and previews aren't offered for a clip"
    );
    assert_eq!(s.js("return document.querySelector('#tool-run').textContent").await, json!("Run on this clip"));
    s.wait_js("document.querySelector('#tool-scope-picks')?.textContent", 10, |v| v == &json!("Picks (2)")).await;
    s.click("#tool-scope-picks").await;
    s.wait_js("document.querySelector('#tool-run').textContent", 5, |v| v == &json!("Run on 2 picked clips")).await;
    s.shot("20d-tool-clips").await;
    s.click("#tool-run").await;
    let said =
        s.wait_js("document.querySelector('#tool-result')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.starts_with("Made "))).await;
    let said = said.as_str().unwrap().to_string();
    assert!(said.ends_with("_fake.txt from 2 clips."), "{said}");
    let name = said.trim_start_matches("Made ").trim_end_matches(" from 2 clips.").to_string();
    // Listed with Show in folder, and under "Made from this" for the clip in view.
    assert_eq!(s.js("return [...document.querySelectorAll('#tool-made li .file')].map(e => e.textContent)").await, json!([name]));
    s.wait_js("[...document.querySelectorAll('#tool-made-from li .file')].map(e => e.textContent)", 10, |v| v == &json!([name])).await;
    s.shot("20e-tool-timeline").await;
    // The file is beside the clips and names both; the library records it against both.
    let out = day.join(&name);
    let body = std::fs::read_to_string(&out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    assert_eq!(body.lines().count(), 2, "{body}");
    let tsv = std::fs::read_to_string(s.run().join("Videos").join(".siftshot").join("tool-outputs.tsv")).unwrap();
    let line = tsv.lines().find(|l| l.contains(&name)).unwrap_or_else(|| panic!("recorded: {tsv}"));
    assert!(line.contains("fake-timeline\t0.1.0") && line.split('\t').count() == 7, "{line}");
    // Leave the day as it was: no picks, no timeline, Tools closed.
    std::fs::remove_file(&out).unwrap();
    s.click("#tools-toggle").await;
    s.wait_js("!document.querySelector('#tools-panel')", 5, TRUE).await;
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    // The day reloaded after the run: tag the clips again.
    let first = tag(s, &format!("{tiles}[0]"), "clip-a2").await;
    let second = tag(s, &format!("{tiles}[1]"), "clip-b2").await;
    for t in [&first, &second] {
        s.press_on(t, "u").await;
        s.wait_js(&format!("!document.querySelector('{t}').classList.contains('flag-pick')"), 5, TRUE).await;
    }
}
