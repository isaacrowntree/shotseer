//! Opening files from outside (links, Explorer/Finder) and playing clips.

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, deep_link);
    step!(c, video);
    step!(c, video_digits_rate_the_clip);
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
        s.js(&format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(s.app(&rel)))).await;
        s.wait_js("!!document.querySelector('#viewer .player video')", 20, TRUE).await;
        s.js("const v = document.querySelector('.player video'); v.muted = true; v.play().catch(() => {}); return 1").await;
        let t = s.wait_js("document.querySelector('.player video').currentTime", 40, |v| v.as_f64().unwrap_or(0.0) > 1.0).await;
        let badge = s.js("return !!document.querySelector('.player .badge')").await;
        println!("video {clip}: playing at {t}, preview stream: {badge}");
        if let Some(p) = want_preview {
            assert_eq!(badge, json!(p), "{clip}: native playback vs preview stream");
        }
        let preview = badge == json!(true);
        // L: 5 s on, as on YouTube; playback continues from there.
        s.press_on(".player", "l").await;
        s.wait_js("document.querySelector('.player video').currentTime", 30, |v| v.as_f64().unwrap_or(0.0) > 3.3).await;
        s.hover(".player .bar", (0.5, 0.5)).await;
        s.wait_js("document.querySelector('.player .peek .when')?.textContent", 10, |v| v.as_str().is_some_and(|s| s.contains(':'))).await;
        s.wait_js("!!document.querySelector('.player .peek .thumb')", 20, TRUE).await;
        s.shot(if preview { "07f-video-preview" } else { "07e-video" }).await;
        s.press("g").await;
        s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
    }
}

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
