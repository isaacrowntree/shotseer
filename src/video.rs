//! Video frames through ffmpeg, which the installer puts beside siftshot (or any ffmpeg on PATH).
//!
//! A clip's preview is its own first frame, decoded with the colour tags the camera wrote
//! (Rec.709, video range…), so it looks like the footage rather than like the small,
//! differently toned thumbnail some cameras leave on the card.

use image::RgbImage;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// The ffmpeg siftshot will use: `SIFTSHOT_FFMPEG`, one beside the app, the downloaded component, then PATH.
pub fn ffmpeg() -> Option<&'static Path> {
    static FF: OnceLock<Option<PathBuf>> = OnceLock::new();
    FF.get_or_init(|| {
        let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        let mut cands: Vec<PathBuf> = std::env::var_os("SIFTSHOT_FFMPEG").map(PathBuf::from).into_iter().collect();
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
            cands.push(dir.join(exe));
        }
        cands.into_iter().find(|p| p.is_file()).or_else(crate::components::ffmpeg_path)
    })
    .as_deref()
}

fn command(exe: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up per thumbnail
    }
    c
}

/// The clip's first frame, no larger than `max` px on its long edge, upright.
pub fn frame(path: &Path, max: u32) -> Option<RgbImage> {
    let ff = ffmpeg()?;
    let m = max.clamp(16, 3840);
    let vf = format!(
        "scale='min(iw,{m})':'min(ih,{m})':force_original_aspect_ratio=decrease:in_range=auto:out_range=pc:flags=bicubic,format=rgb24"
    );
    let mut cmd = command(ff);
    cmd.args(["-nostdin", "-v", "error", "-threads", "4", "-i"]).arg(path).args([
        "-map",
        "0:v:0",
        "-frames:v",
        "1",
        "-vf",
        &vf,
        "-f",
        "image2pipe",
        "-c:v",
        "ppm",
        "-",
    ]);
    let out = run_for(cmd, std::time::Duration::from_secs(30))?;
    image::load_from_memory_with_format(&out, image::ImageFormat::Pnm).ok().map(|i| i.to_rgb8())
}

/// The clip's frame at `at` seconds, at its full size (at most 8192 px on the long edge), upright:
/// "Save frame" (J5-18). None without ffmpeg or past the end.
pub fn frame_at(path: &Path, at: f64) -> Option<RgbImage> {
    let ff = ffmpeg()?;
    let vf =
        "scale='min(iw,8192)':'min(ih,8192)':force_original_aspect_ratio=decrease:in_range=auto:out_range=pc:flags=bicubic,format=rgb24";
    let mut cmd = command(ff);
    // -ss before -i seeks to the keyframe before, then decodes up to the exact time.
    cmd.args(["-nostdin", "-v", "error", "-threads", "4", "-ss", &format!("{:.3}", at.max(0.0)), "-i"]).arg(path).args([
        "-map",
        "0:v:0",
        "-frames:v",
        "1",
        "-vf",
        vf,
        "-f",
        "image2pipe",
        "-c:v",
        "ppm",
        "-",
    ]);
    let out = run_for(cmd, std::time::Duration::from_secs(60))?;
    image::load_from_memory_with_format(&out, image::ImageFormat::Pnm).ok().map(|i| i.to_rgb8())
}

/// Run a tool, returning its stdout if it succeeds within `limit` (a damaged file or a stuck
/// network drive must not hang a thumbnail worker forever); otherwise it's killed.
pub fn run_for(cmd: Command, limit: std::time::Duration) -> Option<Vec<u8>> {
    let (ok, buf) = run_limited(cmd, limit)?;
    (ok && !buf.is_empty()).then_some(buf)
}

/// Run a tool that writes a file rather than stdout: did it succeed within `limit`? (Killed if not.)
pub fn run_ok_for(cmd: Command, limit: std::time::Duration) -> bool {
    run_limited(cmd, limit).is_some_and(|(ok, _)| ok)
}

/// (succeeded in time, stdout).
fn run_limited(mut cmd: Command, limit: std::time::Duration) -> Option<(bool, Vec<u8>)> {
    use std::io::Read;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = vec![];
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let t = std::time::Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if t.elapsed() < limit => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let buf = reader.join().ok()?;
    Some((ok, buf))
}

// ---------- playback: probing, scrub storyboards, a live preview stream ----------

/// ffprobe beside the ffmpeg in use (both ship together), else on PATH (and Homebrew/MacPorts on macOS).
pub fn ffprobe() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" };
    ffmpeg().and_then(|f| f.parent()).map(|d| d.join(exe)).filter(|p| p.is_file()).or_else(|| crate::components::which("ffprobe"))
}

/// What the player needs to know about a clip.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct VideoInfo {
    pub duration: f64,
    // As displayed: a clip recorded rotated by ±90° (phones held upright) has its sides swapped.
    pub width: u32,
    pub height: u32,
    /// Recorded rotated by ±90° (ffmpeg turns it upright when decoding in software).
    #[serde(skip)]
    pub rotated: bool,
    pub fps: f64,
    /// e.g. "hevc", "h264"
    pub codec: String,
    /// e.g. "yuv422p10le"
    pub pix_fmt: String,
    pub has_audio: bool,
    /// A `video/mp4; codecs=…` type for `canPlayType` (None: no browser plays this codec).
    pub mime: Option<String>,
    /// Chroma or codec no browser engine decodes (4:2:2, 4:4:4, ProRes…): play the live preview stream.
    pub needs_preview: bool,
}

pub fn probe(path: &Path) -> anyhow::Result<VideoInfo> {
    let fp = ffprobe().ok_or_else(|| anyhow::anyhow!("ffprobe isn't installed (Settings › Updates & components)"))?;
    let mut cmd = command(&fp);
    // `-i`: the path is always an input, even one that starts with "-" or looks like an option.
    cmd.args(["-v", "error", "-print_format", "json", "-show_streams", "-show_format", "-i"]).arg(path);
    let out =
        run_for(cmd, std::time::Duration::from_secs(30)).ok_or_else(|| anyhow::anyhow!("ffprobe couldn't read {}", path.display()))?;
    let j: serde_json::Value = serde_json::from_slice(&out)?;
    let streams = j["streams"].as_array().cloned().unwrap_or_default();
    let v = streams.iter().find(|s| s["codec_type"] == "video").ok_or_else(|| anyhow::anyhow!("no video stream"))?;
    let num = |s: &serde_json::Value| s.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| s.as_f64());
    let rate = v["avg_frame_rate"].as_str().or(v["r_frame_rate"].as_str()).unwrap_or("25/1");
    let fps = match rate.split_once('/') {
        Some((a, b)) => a.parse::<f64>().unwrap_or(25.0) / b.parse::<f64>().unwrap_or(1.0).max(1.0),
        None => rate.parse().unwrap_or(25.0),
    };
    let codec = v["codec_name"].as_str().unwrap_or("").to_string();
    let pix_fmt = v["pix_fmt"].as_str().unwrap_or("").to_string();
    let mime = codec_mime(&codec, &pix_fmt, native_hevc_422());
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let audio = if has_audio { ", mp4a.40.2" } else { "" };
    let rotated = is_rotated_quarter(v);
    let (w, h) = (v["width"].as_u64().unwrap_or(0) as u32, v["height"].as_u64().unwrap_or(0) as u32);
    let (width, height) = if rotated { (h, w) } else { (w, h) };
    Ok(VideoInfo {
        duration: num(&j["format"]["duration"]).or_else(|| num(&v["duration"])).unwrap_or(0.0),
        width,
        height,
        rotated,
        fps,
        needs_preview: mime.is_none(),
        mime: mime.map(|m| format!("video/mp4; codecs=\"{m}{audio}\"")),
        codec,
        pix_fmt,
        has_audio,
    })
}

/// The `codecs=` value a webview may play natively, or None (play the live preview). `hevc_422`:
/// this webview decodes HEVC Range Extensions 4:2:2 (Sony's 10-bit 4:2:2), which WKWebView on
/// Apple silicon does in hardware (docs/research/apple-silicon.md); Chromium/WebView2 don't.
fn codec_mime(codec: &str, pix_fmt: &str, hevc_422: bool) -> Option<&'static str> {
    let chroma_420 = pix_fmt.starts_with("yuv420") || pix_fmt.starts_with("yuvj420") || pix_fmt == "nv12" || pix_fmt == "p010le";
    let chroma_422 = pix_fmt.starts_with("yuv422") || pix_fmt.starts_with("yuvj422");
    let ten_bit = pix_fmt.contains("10");
    match codec {
        "h264" if chroma_420 && !ten_bit => Some("avc1.640033"),
        "hevc" if chroma_420 => Some(if ten_bit { "hvc1.2.4.L153.B0" } else { "hvc1.1.6.L153.B0" }),
        // stream MAC: Rext profile (4), 4:2:2 10-bit constraint flags; the UI still asks canPlayType
        // and falls back to the preview stream if the webview refuses or fails to decode it.
        "hevc" if chroma_422 && hevc_422 => Some("hvc1.4.10.L153.B0"),
        "vp9" if chroma_420 => Some("vp09.00.50.08"),
        "av1" if chroma_420 => Some("av01.0.08M.08"),
        _ => None,
    }
}

/// Does this platform's webview play 4:2:2 HEVC? macOS (WKWebView, hardware decode) unless the
/// Apple routes are switched off (`SIFTSHOT_APPLE=0`); never Windows (WebView2 says "no").
fn native_hevc_422() -> bool {
    #[cfg(target_os = "macos")]
    return crate::apple::enabled();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Does ffprobe's video stream say it's displayed turned by ±90° (display matrix side data, or
/// the older `rotate` tag)?
fn is_rotated_quarter(v: &serde_json::Value) -> bool {
    let side = v["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|s| s["rotation"].as_f64().or_else(|| s["rotation"].as_str().and_then(|r| r.parse().ok())));
    let tag = v["tags"]["rotate"].as_str().and_then(|r| r.parse::<f64>().ok());
    side.or(tag).is_some_and(|deg| (deg.round() as i64).rem_euclid(180) == 90)
}

/// The preview stream's frame size: 1280 px on the long edge, the clip's displayed aspect, even sides.
fn preview_size(info: &VideoInfo) -> (u32, u32) {
    let even = |x: f64| ((x / 2.0).round() as u32 * 2).max(2);
    let (w, h) = (info.width as f64, info.height as f64);
    if w <= 0.0 || h <= 0.0 {
        (1280, 720)
    } else if w >= h {
        (1280, even(1280.0 * h / w))
    } else {
        (even(1280.0 * w / h), 1280)
    }
}

/// Scrub thumbnails: one sprite of up to 100 frames (10 × 10) spread over the clip.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct Storyboard {
    /// The sprite JPEG on disk (cached).
    #[specta(type = String)]
    pub image: PathBuf,
    pub cols: u32,
    pub rows: u32,
    pub count: u32,
    /// Seconds between frames.
    pub interval: f64,
    pub tile_w: u32,
    pub tile_h: u32,
}

/// Make (or reuse) the storyboard for a clip in `cache`. Only keyframes are decoded, so even a
/// 30-minute 4K clip takes a few seconds.
pub fn storyboard(path: &Path, info: &VideoInfo, cache: &Path) -> anyhow::Result<Storyboard> {
    let ff = ffmpeg().ok_or_else(|| anyhow::anyhow!("ffmpeg isn't installed"))?;
    let md = std::fs::metadata(path)?;
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let key = blake3::hash(format!("sb2|{}|{}|{mtime}", path.display(), md.len()).as_bytes()).to_hex();
    std::fs::create_dir_all(cache)?;
    let image = cache.join(format!("{}.jpg", &key[..32]));
    let (tile_w, cols) = (160u32, 10u32);
    let tile_h = if info.width > 0 { ((tile_w as f64 * info.height as f64 / info.width as f64).round() as u32).max(2) & !1 } else { 90 };
    let count = ((info.duration / 1.0).ceil() as u32).clamp(1, 100);
    let interval = (info.duration / count as f64).max(0.04);
    let rows = count.div_ceil(cols);
    let sb = Storyboard { image: image.clone(), cols, rows, count, interval, tile_w, tile_h };
    if image.is_file() {
        return Ok(sb);
    }
    let vf = format!("fps=1/{interval:.4},scale={tile_w}:{tile_h}:out_range=pc,format=yuvj420p,tile={cols}x{rows}");
    let tmp = image.with_extension("part.jpg");
    let mut cmd = command(ff);
    cmd.args(["-nostdin", "-v", "error"]);
    // Long clips: decode keyframes only (fast). Short ones may have a single keyframe, so decode them fully.
    if info.duration > 120.0 {
        cmd.args(["-skip_frame", "nokey"]);
    }
    cmd.arg("-i").arg(path).args(["-map", "0:v:0", "-an", "-vf", &vf, "-frames:v", "1", "-q:v", "5", "-y"]).arg(&tmp);
    // Bounded: a damaged clip or a stalled drive must not hold a media server thread forever.
    let ok = run_ok_for(cmd, std::time::Duration::from_secs(180));
    if !ok || !tmp.is_file() {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("couldn't make the storyboard for {}", path.display());
    }
    std::fs::rename(&tmp, &image)?;
    Ok(sb)
}

/// The ways siftshot can turn a clip into a browser-playable stream, fastest first.
/// Each is tried until one produces output (and remembered for this run).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pipeline {
    /// Intel Quick Sync: decode (incl. Sony 10-bit 4:2:2 HEVC), scale and encode on the iGPU.
    Qsv,
    /// Apple VideoToolbox decode + encode.
    VideoToolbox,
    /// Software decode, OpenH264 encode (in the LGPL builds siftshot downloads).
    OpenH264,
    /// Software decode, x264 (in GPL builds, e.g. Homebrew's).
    X264,
}

fn encoders() -> &'static str {
    static E: OnceLock<String> = OnceLock::new();
    E.get_or_init(|| {
        ffmpeg()
            .and_then(|ff| command(ff).args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).output().ok())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    })
}

/// The pipelines this ffmpeg supports, fastest first.
pub fn pipelines() -> Vec<Pipeline> {
    let e = encoders();
    let mut v = vec![];
    if cfg!(target_os = "macos") && e.contains("h264_videotoolbox") {
        v.push(Pipeline::VideoToolbox);
    }
    if cfg!(windows) && e.contains("h264_qsv") {
        v.push(Pipeline::Qsv);
    }
    if e.contains("libopenh264") {
        v.push(Pipeline::OpenH264);
    }
    if e.contains("libx264") {
        v.push(Pipeline::X264);
    }
    v
}

/// ffmpeg writing a fragmented MP4 (H.264 720p 25 fps + AAC) of the clip from `start` seconds to
/// stdout, with timestamps that continue from `start`, ready for Media Source Extensions.
pub fn live_command(path: &Path, start: f64, info: &VideoInfo, p: Pipeline) -> Option<Command> {
    let ff = ffmpeg()?;
    // Quick Sync frames stay on the GPU, where ffmpeg's automatic rotation can't turn them: a
    // rotated clip (a phone held upright) goes through a pipeline that decodes in software.
    if p == Pipeline::Qsv && info.rotated {
        return None;
    }
    let mut c = command(ff);
    c.args(["-nostdin", "-v", "error"]);
    let s = format!("{start:.3}");
    match p {
        Pipeline::Qsv => c.args(["-hwaccel", "qsv", "-hwaccel_output_format", "qsv"]),
        Pipeline::VideoToolbox => c.args(["-hwaccel", "videotoolbox"]),
        Pipeline::OpenH264 | Pipeline::X264 => c.args(["-threads", "0"]),
    };
    c.args(["-ss", &s, "-i"]).arg(path).args(["-map", "0:v:0"]);
    if info.has_audio {
        c.args(["-map", "0:a:0", "-c:a", "aac", "-b:a", "160k", "-ac", "2"]);
    }
    // Explicit even sides in the clip's displayed aspect (portrait, 4:3, 17:9 keep their shape).
    let (w, h) = preview_size(info);
    match p {
        Pipeline::Qsv => {
            c.args(["-vf", &format!("vpp_qsv=w={w}:h={h}:framerate=25:format=nv12"), "-c:v", "h264_qsv", "-b:v", "6M", "-g", "25"])
        }
        Pipeline::VideoToolbox => {
            c.args(["-vf", &format!("fps=25,scale={w}:{h}"), "-c:v", "h264_videotoolbox", "-b:v", "6M", "-g", "25", "-realtime", "1"])
        }
        Pipeline::OpenH264 => {
            c.args(["-vf", &format!("fps=25,scale={w}:{h},format=yuv420p"), "-c:v", "libopenh264", "-b:v", "5M", "-g", "25"])
        }
        Pipeline::X264 => c.args([
            "-vf",
            &format!("fps=25,scale={w}:{h},format=yuv420p"),
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-tune",
            "zerolatency",
            "-crf",
            "23",
            "-g",
            "25",
        ]),
    };
    c.args(["-output_ts_offset", &s, "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"]);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(width: u32, height: u32) -> VideoInfo {
        VideoInfo {
            duration: 1.0,
            width,
            height,
            rotated: false,
            fps: 25.0,
            codec: "hevc".into(),
            pix_fmt: "yuv422p10le".into(),
            has_audio: false,
            mime: None,
            needs_preview: true,
        }
    }

    #[test]
    fn sony_422_plays_natively_only_where_the_webview_decodes_it() {
        // macOS: WKWebView plays Sony's 10-bit 4:2:2 HEVC itself (no 720p ffmpeg preview).
        assert_eq!(codec_mime("hevc", "yuv422p10le", true), Some("hvc1.4.10.L153.B0"));
        // Windows (WebView2) and macOS with SIFTSHOT_APPLE=0: the preview stream, as before.
        assert_eq!(codec_mime("hevc", "yuv422p10le", false), None);
        assert_eq!(codec_mime("hevc", "yuv420p10le", false), Some("hvc1.2.4.L153.B0"));
        assert_eq!(codec_mime("h264", "yuv422p10le", true), None, "10-bit 4:2:2 H.264 stays on the preview");
        assert_eq!(codec_mime("prores", "yuv422p10le", true), None);
        #[cfg(windows)]
        assert!(!native_hevc_422());
    }

    #[test]
    fn preview_keeps_the_shape() {
        assert_eq!(preview_size(&info(3840, 2160)), (1280, 720));
        assert_eq!(preview_size(&info(2160, 3840)), (720, 1280));
        assert_eq!(preview_size(&info(4096, 2160)), (1280, 676)); // 17:9
        assert_eq!(preview_size(&info(1440, 1080)), (1280, 960)); // 4:3
        assert_eq!(preview_size(&info(0, 0)), (1280, 720));
    }

    #[test]
    fn rotation() {
        let side = serde_json::json!({"side_data_list": [{"side_data_type": "Display Matrix", "rotation": -90}]});
        assert!(is_rotated_quarter(&side));
        assert!(is_rotated_quarter(&serde_json::json!({"tags": {"rotate": "270"}})));
        assert!(!is_rotated_quarter(&serde_json::json!({"tags": {"rotate": "180"}})));
        assert!(!is_rotated_quarter(&serde_json::json!({})));
    }
}
