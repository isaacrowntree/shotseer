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

/// Run a tool, returning its stdout if it succeeds within `limit` (a damaged file or a stuck
/// network drive must not hang a thumbnail worker forever); otherwise it's killed.
pub fn run_for(mut cmd: Command, limit: std::time::Duration) -> Option<Vec<u8>> {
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
    (ok && !buf.is_empty()).then_some(buf)
}

// ---------- playback: probing, scrub storyboards, a live preview stream ----------

/// ffprobe beside the ffmpeg in use (both ship together), else on PATH.
pub fn ffprobe() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" };
    ffmpeg()
        .and_then(|f| f.parent())
        .map(|d| d.join(exe))
        .filter(|p| p.is_file())
        .or_else(|| std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file()))
}

/// What the player needs to know about a clip.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct VideoInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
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
    cmd.args(["-v", "error", "-print_format", "json", "-show_streams", "-show_format"]).arg(path);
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
    let chroma_420 = pix_fmt.starts_with("yuv420") || pix_fmt.starts_with("yuvj420") || pix_fmt == "nv12" || pix_fmt == "p010le";
    let ten_bit = pix_fmt.contains("10");
    let mime = match codec.as_str() {
        "h264" if chroma_420 && !ten_bit => Some("avc1.640033"),
        "hevc" if chroma_420 => Some(if ten_bit { "hvc1.2.4.L153.B0" } else { "hvc1.1.6.L153.B0" }),
        "vp9" if chroma_420 => Some("vp09.00.50.08"),
        "av1" if chroma_420 => Some("av01.0.08M.08"),
        _ => None,
    };
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let audio = if has_audio { ", mp4a.40.2" } else { "" };
    Ok(VideoInfo {
        duration: num(&j["format"]["duration"]).or_else(|| num(&v["duration"])).unwrap_or(0.0),
        width: v["width"].as_u64().unwrap_or(0) as u32,
        height: v["height"].as_u64().unwrap_or(0) as u32,
        fps,
        needs_preview: mime.is_none(),
        mime: mime.map(|m| format!("video/mp4; codecs=\"{m}{audio}\"")),
        codec,
        pix_fmt,
        has_audio,
    })
}

/// Scrub thumbnails: one sprite of up to 100 frames (10 × 10) spread over the clip.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct Storyboard {
    /// The sprite JPEG on disk (cached).
    #[ts(type = "string")]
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
    let key = blake3::hash(format!("sb1|{}|{}|{mtime}", path.display(), md.len()).as_bytes()).to_hex();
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
    let ok = cmd
        .arg("-i")
        .arg(path)
        .args(["-map", "0:v:0", "-an", "-vf", &vf, "-frames:v", "1", "-q:v", "5", "-y"])
        .arg(&tmp)
        .stdin(Stdio::null())
        .status()?
        .success();
    if !ok || !tmp.is_file() {
        anyhow::bail!("couldn't make the storyboard for {}", path.display());
    }
    std::fs::rename(&tmp, &image)?;
    Ok(sb)
}

/// The ways siftshot can turn a clip into a browser-playable stream, fastest first.
/// Each is tried until one produces output (and remembered for this run).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    let even = |w: u32| if info.width >= info.height { (1280, -2) } else { (-2, w as i32) };
    let (w, h) = even(1280);
    match p {
        Pipeline::Qsv => c.args(["-vf", "vpp_qsv=w=1280:h=720:framerate=25:format=nv12", "-c:v", "h264_qsv", "-b:v", "6M", "-g", "25"]),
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
