//! perfcard: synthetic cards and libraries at scale for the performance harness (`cargo xtask perf`).
//!
//! ```text
//! perfcard <card-dir> --shots N [--raw-mb M] [--px WxH] [--scenes K]
//!          [--library <dir> --library-shots L [--big-day 3000]] [--settings <file.json>] [--templates <dir>]
//! ```
//! - Every shot is a RAW (TIFF with EXIF and an embedded full-size JPEG, like a Sony ARW) + its JPEG twin,
//!   cloned from a few template pictures (K scenes × sharp / soft / very soft) and patched in their first
//!   4 KB block: the shot time and a seed, so every file's content (BLAKE3) is unique, and lengthened by up to
//!   4 MB (a hole) so sizes differ as real files' do.
//! - Bursts of 2–6 frames of one scene with mixed sharpness, singles in between, ~10 hours a day.
//! - On macOS the files are APFS clones (`clonefile`): 50k shots of 35 MB cost a few hundred MB of disk.
//!   Elsewhere `std::fs::copy` (block-cloned on a Windows Dev Drive / ReFS; plain copies otherwise: use
//!   `--raw-mb 1` there). Templates must be on the same volume as the outputs (default: `<card>.templates`).
//! - `--library` lays out day folders (`{year}/{date}`): one big day of `--big-day` shots (the oldest),
//!   the rest ~400 a day. `--settings` writes a settings file (`SHOTSEER_CONFIG`) with that library.
//!
//! Folders it writes are marked `.perfcard`; it refuses to replace a folder without that mark.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use chrono::{Duration, NaiveDate, NaiveDateTime};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

#[path = "perfkit/mod.rs"]
mod perfkit;

const DATE0: &str = "2000:01:01 00:00:00";
const SEED0: &[u8; 16] = b"SEED0000SEED0000";
const HEAD: usize = 4096;

/// One template file: its path and the patch points in its first block.
struct Template {
    path: PathBuf,
    len: u64,
    head: Vec<u8>,
    dates: Vec<usize>,
    seeds: Vec<usize>,
}

impl Template {
    fn new(path: PathBuf) -> Template {
        let b = std::fs::read(&path).expect("template");
        let head = b[..b.len().min(HEAD)].to_vec();
        let find =
            |pat: &[u8]| -> Vec<usize> { (0..head.len().saturating_sub(pat.len())).filter(|&i| &head[i..i + pat.len()] == pat).collect() };
        let (dates, seeds) = (find(DATE0.as_bytes()), find(SEED0));
        assert!(!dates.is_empty() && !seeds.is_empty(), "{}: patch points not in the first block", path.display());
        Template { path, len: b.len() as u64, head, dates, seeds }
    }

    /// Clone to `to`, then write the patched first block (shot time, seed).
    fn stamp(&self, to: &Path, taken: &str, seed: u64) {
        clone(&self.path, to);
        let mut h = self.head.clone();
        for &o in &self.dates {
            h[o..o + 19].copy_from_slice(taken.as_bytes());
        }
        let s = format!("{seed:016x}");
        for &o in &self.seeds {
            h[o..o + 16].copy_from_slice(s.as_bytes());
        }
        use std::io::{Seek, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(to).expect("open clone");
        f.seek(std::io::SeekFrom::Start(0)).unwrap();
        f.write_all(&h).expect("patch clone");
        // Sizes differ like real files (the import's duplicate check compares sizes first): up to 4 MB more,
        // a hole at the end (zeros after the JPEG's end marker / the raw data), so it costs no disk.
        let extra = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(self.len) >> 40 & 0x3F_FFFF;
        f.set_len(self.len + extra).expect("extend clone");
    }
}

#[cfg(target_os = "macos")]
fn clone(from: &Path, to: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let (a, b) = (std::ffi::CString::new(from.as_os_str().as_bytes()).unwrap(), std::ffi::CString::new(to.as_os_str().as_bytes()).unwrap());
    let _ = std::fs::remove_file(to);
    // SAFETY: `a` and `b` are NUL-terminated paths alive for the call.
    if unsafe { libc::clonefile(a.as_ptr(), b.as_ptr(), 0) } != 0 {
        static WARN: std::sync::Once = std::sync::Once::new();
        WARN.call_once(|| eprintln!("perfcard: clonefile failed ({}): copying instead", std::io::Error::last_os_error()));
        std::fs::copy(from, to).expect("copy");
    }
}

#[cfg(not(target_os = "macos"))]
fn clone(from: &Path, to: &Path) {
    std::fs::copy(from, to).expect("copy");
}

/// A JPEG of `img` with an EXIF APP1 (placeholder time) and a COM segment holding the seed.
fn jpeg(img: &image::RgbImage) -> Vec<u8> {
    let j = shotseer::testkit::with_exif(&shotseer::preview::encode_jpeg(img, 90).expect("encode"), DATE0);
    // SOI + APP1 (its length is at 4..6), then the seed comment.
    let app1_end = 4 + u16::from_be_bytes([j[4], j[5]]) as usize;
    let mut out = j[..app1_end].to_vec();
    out.extend([0xFF, 0xFE, 0x00, 18]);
    out.extend(SEED0);
    out.extend(&j[app1_end..]);
    out
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, a: u64, b: u64) -> u64 {
        a + (self.next() * (b - a + 1) as f64) as u64 % (b - a + 1)
    }
}

/// (shot time, scene, variant 0 sharp / 1 soft / 2 very soft) for `n` shots over a ~10 h day.
fn schedule(day: NaiveDate, n: usize, scenes: usize, rng: &mut Rng) -> Vec<(NaiveDateTime, usize, usize)> {
    let mut out = Vec::with_capacity(n);
    let mut t = day.and_hms_opt(9, 0, 0).unwrap();
    let gap = (36_000 / n.max(1) as u64).max(1); // mean seconds between shots
    while out.len() < n {
        let scene = rng.range(0, scenes as u64 - 1) as usize;
        let burst = if rng.next() < 0.35 { rng.range(2, 6) as usize } else { 1 };
        for f in 0..burst.min(n - out.len()) {
            let r = rng.next();
            let v = if burst == 1 {
                usize::from(r > 0.85)
            } else if r < 0.6 {
                0
            } else if r < 0.85 {
                1
            } else {
                2
            };
            out.push((t + Duration::milliseconds(100 * f as i64), scene, v));
        }
        t += Duration::seconds(rng.range(1, 2 * gap * burst as u64) as i64);
    }
    out
}

/// A folder this tool may (re)write: absent, empty, or one it made.
fn fresh(dir: &Path) {
    if dir.exists() {
        let empty = std::fs::read_dir(dir).map(|mut r| r.next().is_none()).unwrap_or(false);
        assert!(empty || dir.join(".perfcard").exists(), "{} exists and wasn't made by perfcard: not touching it", dir.display());
        std::fs::remove_dir_all(dir).expect("remove old fixture");
    }
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(".perfcard"), "synthetic fixture (examples/perfcard.rs)\n").unwrap();
}

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let shots: usize = perfkit::opt(&mut a, "--shots").and_then(|v| v.parse().ok()).unwrap_or(2000);
    let raw_mb: usize = perfkit::opt(&mut a, "--raw-mb").and_then(|v| v.parse().ok()).unwrap_or(24);
    let scenes: usize = perfkit::opt(&mut a, "--scenes").and_then(|v| v.parse().ok()).unwrap_or(24);
    let (w, h) = perfkit::opt(&mut a, "--px")
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((7008u32, 4672u32));
    let library = perfkit::opt(&mut a, "--library").map(PathBuf::from);
    let lib_shots: usize = perfkit::opt(&mut a, "--library-shots").and_then(|v| v.parse().ok()).unwrap_or(0);
    let big_day: usize = perfkit::opt(&mut a, "--big-day").and_then(|v| v.parse().ok()).unwrap_or(3000);
    let settings = perfkit::opt(&mut a, "--settings").map(PathBuf::from);
    let card = PathBuf::from(a.first().expect("usage: perfcard <card-dir> --shots N [...] (see the file's header)"));
    let templates = perfkit::opt(&mut a, "--templates").map(PathBuf::from).unwrap_or_else(|| card.with_extension("templates"));
    let t0 = std::time::Instant::now();

    // Templates: K scenes × 3 sharpness variants, RAW + JPEG each (kept between runs with the same parameters).
    let params = format!("v1 {w}x{h} raw {raw_mb} MB, {scenes} scenes\n");
    if std::fs::read_to_string(templates.join(".perfcard")).ok().as_deref() != Some(params.as_str()) {
        fresh(&templates);
        (0..scenes * 3).into_par_iter().for_each(|i| {
            let (scene, v) = (i / 3, i % 3);
            let seed = 1000 + scene as u64;
            let img = match v {
                0 => shotseer::testkit::picture(seed, w, h),
                _ => {
                    let k = if v == 1 { 3 } else { 8 };
                    let small = shotseer::testkit::picture(seed, w / k, h / k);
                    image::imageops::resize(&small, w, h, image::imageops::FilterType::Triangle)
                }
            };
            let jpg = jpeg(&img);
            let sensor: Vec<u8> = (0..raw_mb << 20).map(|i| (i as u64 ^ seed).wrapping_mul(2654435761) as u8).collect();
            std::fs::write(templates.join(format!("t{i:03}.ARW")), shotseer::testkit::raw_bytes(DATE0, Some(&jpg), &sensor)).unwrap();
            std::fs::write(templates.join(format!("t{i:03}.JPG")), jpg).unwrap();
        });
        std::fs::write(templates.join(".perfcard"), &params).unwrap();
        eprintln!("templates: {} in {:.1?}", scenes * 3, t0.elapsed());
    }
    let tpl: Vec<(Template, Template)> = (0..scenes * 3)
        .map(|i| (Template::new(templates.join(format!("t{i:03}.ARW"))), Template::new(templates.join(format!("t{i:03}.JPG")))))
        .collect();
    let mut rng = Rng(0x5EED);
    // Seeds (and the size padding they pick) differ between invocations writing different folders, so a
    // card and a library made apart never hold identical files.
    let mut seed = card.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(0x100_0000_01B3).wrapping_add(b as u64)) << 32;
    let mut write = |files: Vec<(PathBuf, NaiveDateTime, usize, usize)>| {
        let base = seed;
        seed += files.len() as u64;
        files.par_iter().enumerate().for_each(|(k, (stem, t, scene, v))| {
            let (raw, jpg) = &tpl[scene * 3 + v];
            let taken = t.format("%Y:%m:%d %H:%M:%S").to_string();
            raw.stamp(&stem.with_extension("ARW"), &taken, base + k as u64);
            jpg.stamp(&stem.with_extension("JPG"), &taken, base + k as u64);
        });
    };

    // The card: Sony layout, 4,000 shots per DCIM folder, 1,500 a day from 20 Nov 2026.
    fresh(&card);
    let mut todo = vec![];
    let mut left = shots;
    let mut day = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    while left > 0 {
        let n = left.min(1500);
        todo.extend(schedule(day, n, scenes, &mut rng));
        left -= n;
        day += Duration::days(1);
    }
    let files: Vec<_> = todo
        .into_iter()
        .enumerate()
        .map(|(i, (t, s, v))| {
            let dir = card.join(format!("DCIM/{}MSDCF", 100 + i / 4000));
            (dir.join(format!("DSC{:05}", i % 9999 + 1)), t, s, v)
        })
        .collect();
    for d in files.iter().filter_map(|f| f.0.parent()).collect::<std::collections::BTreeSet<_>>() {
        std::fs::create_dir_all(d).unwrap();
    }
    write(files);
    eprintln!("card: {shots} shots (RAW+JPEG) in {}, {:.1?}", card.display(), t0.elapsed());

    // The library: the big day (oldest), then ~400 a day.
    if let Some(lib) = &library {
        fresh(lib);
        let mut day = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let mut left = lib_shots;
        let mut first = true;
        while left > 0 {
            let n = if first { left.min(big_day) } else { left.min(400) };
            first = false;
            let folder = lib.join(shotseer::plan::render_layout("{year}/{date}", day.and_hms_opt(12, 0, 0).unwrap()));
            std::fs::create_dir_all(&folder).unwrap();
            let files: Vec<_> = schedule(day, n, scenes, &mut rng)
                .into_iter()
                .enumerate()
                .map(|(i, (t, s, v))| (folder.join(format!("DSC{:05}", i + 1)), t, s, v))
                .collect();
            write(files);
            left -= n;
            day += Duration::days(1);
        }
        eprintln!("library: {lib_shots} shots in {}, {:.1?}", lib.display(), t0.elapsed());
    }
    if let Some(s) = settings {
        let mut st = shotseer::config::Settings::default();
        if let Some(lib) = &library {
            st.photos.dest = Some(lib.clone());
            st.videos.dest = Some(lib.with_file_name("videos"));
        }
        st.confirm = false;
        std::fs::write(&s, serde_json::to_vec_pretty(&st).unwrap()).unwrap();
    }
    println!(
        "{}: {shots} shots{}",
        card.display(),
        library.map(|l| format!(", library {} ({lib_shots})", l.display())).unwrap_or_default()
    );
}
