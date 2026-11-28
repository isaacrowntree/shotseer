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
    let rel: Vec<String> =
        local_clip.strip_prefix(s.run()).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
    open_and_play(s, &s.app(&rel), clip).await;
    let at =
        s.js("const v = document.querySelector('.player video'), t = v.currentTime; v.dispatchEvent(new Event('error')); return t").await;
    let at = at.as_f64().unwrap();
    s.wait_js("!!document.querySelector('.player .badge')", 10, TRUE).await;
    let t = played_past(s, clip, at + 0.5, 30).await;
    println!("video {clip}: decode error at {at:.2} s, preview stream playing at {t:.2} s");
    assert!(t < at + 4.0, "{clip}: the preview stream carries on from {at} s, not from the start (at {t})");
    assert_eq!(s.js("return document.querySelector('.player .err')?.textContent ?? null").await, Value::Null, "{clip}: no error shown");
    s.press("g").await;
    s.wait_js("!document.querySelector('#viewer')", 5, TRUE).await;
}

/// Open a clip in the viewer and play it with the big play button once the player has loaded the clip's
/// header (the file's, or the preview stream's first segment), as a person would; returns the time once it
/// played past 1 s. Not on the source alone: the preview stream sets it before its stream starts, and the
/// button makes way for the spinner while that first segment loads.
async fn open_and_play(s: &Session, app_path: &str, clip: &str) -> f64 {
    s.js(&format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(app_path))).await;
    s.wait_js("!!document.querySelector('#viewer .player video')", 20, TRUE).await;
    s.js(PLAYER_LOG).await;
    s.wait_js("document.querySelector('.player video').readyState >= 1 && !!document.querySelector('.player .big')", 30, TRUE).await;
    s.js("document.querySelector('.player video').muted = true; return 1").await;
    s.click(".player .big").await;
    played_past(s, clip, 1.0, 40).await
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
