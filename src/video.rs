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
    let out = command(ff)
        .args(["-nostdin", "-v", "error", "-threads", "4", "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-frames:v", "1", "-vf", &vf, "-f", "image2pipe", "-c:v", "ppm", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Pnm).ok().map(|i| i.to_rgb8())
}
