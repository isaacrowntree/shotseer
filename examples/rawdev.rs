//! Raw develop against the camera's picture (ADR 0023): for each raw, the camera's embedded JPEG and
//! siftshot's raw develop (Core Image on a Mac, and the in-house ARW decoder) rendered through the
//! same develop path with no edit (lens correction included), then compared:
//!
//! * colour: mean ΔE (CIEDE2000 and CIE 1976) on skin, on mid-greys and on everything, at 1/6 size
//!   (so the camera's sharpening and noise don't count, only tone and colour);
//! * tone: mean L* difference per band of the camera's L*;
//! * geometry: where features land, by block matching at full size in five places;
//! * time per photo at full size.
//!
//! `cargo run --release --example rawdev -- <out-dir> <raw>…` (writes a 1600 px copy of each render).
//!
//! Two more modes:
//! * `-- --profile <raw>…`: where a develop's time goes (decode, demosaic, noise reduction, the
//!   camera match, the lens step, JPEG), at full and half size, each step timed on its own;
//! * `-- --identity <dir> <raw>…`: the full-size develop and its render (no edit, lens on), as 8-bit
//!   RGB, written to `<dir>` the first time and compared with what's there afterwards (max and mean
//!   difference, pixels off by more than 1/255): run it on main, then on a change that must keep
//!   full-size pictures as they were;
//! * `-- --survey <folder or raw>…`: per raw (every make; for Sony the raw type from its tags, so a
//!   folder of test frames shot in each of the camera's raw modes can be checked): decoded or not,
//!   the sensor data's frame against the camera's embedded JPEG, the route that developed it and
//!   the camera match's ΔE, or that it falls back to the camera's picture (`SIFTSHOT_LOG=warn` says why);
//! * `-- --preview <raw>…`: the Edit view's developed source (`thumbs::get_developed` at the 2560
//!   rung: develop, orient, JPEG q92) the first time (no caches), with the fit cached, and again.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use siftshot::develop::{Decoded, Edit, render_decoded};
use siftshot::rawdev::{self, Route, fit};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn to_f32(img: &image::RgbImage) -> Vec<f32> {
    img.as_raw().iter().map(|&v| v as f32 / 255.0).collect()
}

fn luma(img: &image::RgbImage) -> Vec<f32> {
    img.pixels().map(|p| 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32).collect()
}

/// Where a patch of `a` around (cx, cy) lands in `b`: sub-pixel shift (b − a) by block matching on
/// gradients, ±`r` px.
fn shift(a: &[f32], b: &[f32], w: usize, h: usize, cx: usize, cy: usize, r: isize) -> (f32, f32, f32) {
    let n = 192isize;
    let grad = |img: &[f32], x: isize, y: isize| {
        let at = |x: isize, y: isize| img[(y.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize];
        (at(x + 1, y) - at(x - 1, y), at(x, y + 1) - at(x, y - 1))
    };
    let mut best = (f32::MAX, 0isize, 0isize);
    let mut cost = vec![vec![0f32; (2 * r + 1) as usize]; (2 * r + 1) as usize];
    for dy in -r..=r {
        for dx in -r..=r {
            let mut s = 0f32;
            for y in (cy as isize - n / 2..cy as isize + n / 2).step_by(2) {
                for x in (cx as isize - n / 2..cx as isize + n / 2).step_by(2) {
                    let (ga, gb) = (grad(a, x, y), grad(b, x + dx, y + dy));
                    s += (ga.0 - gb.0).abs() + (ga.1 - gb.1).abs();
                }
            }
            cost[(dy + r) as usize][(dx + r) as usize] = s;
            if s < best.0 {
                best = (s, dx, dy);
            }
        }
    }
    let sub = |m: f32, c: f32, p: f32| if m + p - 2.0 * c > 0.0 { 0.5 * (m - p) / (m + p - 2.0 * c) } else { 0.0 };
    let (bx, by) = ((best.1 + r) as usize, (best.2 + r) as usize);
    let fx = if bx > 0 && bx < 2 * r as usize { sub(cost[by][bx - 1], cost[by][bx], cost[by][bx + 1]) } else { 0.0 };
    let fy = if by > 0 && by < 2 * r as usize { sub(cost[by - 1][bx], cost[by][bx], cost[by + 1][bx]) } else { 0.0 };
    // Confidence: how much the best beats the zero shift's neighbours on average.
    let mean = cost.iter().flatten().sum::<f32>() / ((2 * r + 1) * (2 * r + 1)) as f32;
    (best.1 as f32 + fx, best.2 as f32 + fy, mean / best.0.max(1e-6))
}

struct Stats {
    skin: (f64, f64, f64),
    grey: (f64, f64, f64),
    all: (f64, f64, f64),
    bands: Vec<(f64, f64)>,
    /// The same inside the centre (half the half-diagonal), where the lens changes little.
    centre: Vec<(f64, f64)>,
}

fn compare(old: &image::RgbImage, new: &image::RgbImage) -> Stats {
    let (w, h) = (old.width() as usize, old.height() as usize);
    let (sw, sh) = (w / 6, h / 6);
    let a = rawdev::area_resize(&to_f32(old), w, h, sw, sh);
    let b = rawdev::area_resize(&to_f32(new), w, h, sw, sh);
    let mut skin = (0f64, 0f64, 0f64);
    let mut grey = (0f64, 0f64, 0f64);
    let mut all = (0f64, 0f64, 0f64);
    let mut bands = vec![(0f64, 0f64); 10];
    let mut centre = vec![(0f64, 0f64); 10];
    for i in (0..a.len()).step_by(3) {
        let (pa, pb) = ([a[i], a[i + 1], a[i + 2]], [b[i], b[i + 1], b[i + 2]]);
        let (la, lb) = (fit::lab(pa), fit::lab(pb));
        let (d00, d76) = (fit::delta_e2000(la, lb) as f64, fit::delta_e76(la, lb) as f64);
        let (r, g, bl) = (pa[0] * 255.0, pa[1] * 255.0, pa[2] * 255.0);
        let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * bl;
        let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * bl;
        let chroma = la[1].hypot(la[2]);
        let add = |s: &mut (f64, f64, f64)| {
            s.0 += d00;
            s.1 += d76;
            s.2 += 1.0;
        };
        if (77.0..=127.0).contains(&cb) && (137.0..=173.0).contains(&cr) && (25.0..=90.0).contains(&la[0]) && chroma > 8.0 {
            add(&mut skin);
        }
        if chroma < 6.0 && (30.0..=70.0).contains(&la[0]) {
            add(&mut grey);
        }
        add(&mut all);
        let k = ((la[0] / 10.0) as usize).min(9);
        bands[k].0 += (lb[0] - la[0]) as f64;
        bands[k].1 += 1.0;
        let (x, y) = ((i / 3 % sw) as f32 - sw as f32 / 2.0, (i / 3 / sw) as f32 - sh as f32 / 2.0);
        if x.hypot(y) < (sw as f32).hypot(sh as f32) / 4.0 {
            centre[k].0 += (lb[0] - la[0]) as f64;
            centre[k].1 += 1.0;
        }
    }
    Stats { skin, grey, all, bands, centre }
}

fn mean(s: (f64, f64, f64)) -> String {
    if s.2 == 0.0 { "n/a".into() } else { format!("ΔE00 {:.2} / ΔE76 {:.2} ({} px)", s.0 / s.2, s.1 / s.2, s.2) }
}

/// CPU time of the whole process so far (all threads), in seconds: unlike wall time, it hardly
/// moves when other work shares the machine.
fn cpu() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: rusage is plain integers, for which all zeroes is a valid value.
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: getrusage fills the struct it's given.
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
        let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 * 1e-6;
        t(u.ru_utime) + t(u.ru_stime)
    }
    #[cfg(not(unix))]
    0.0
}

/// Time `f` (wall and CPU), print it as one line of the profile, return its value.
fn span<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let (t, c) = (Instant::now(), cpu());
    let v = f();
    println!("    {what:<44} {:>7.0} ms wall {:>7.0} ms CPU", t.elapsed().as_secs_f64() * 1e3, (cpu() - c) * 1e3);
    v
}

fn profile(files: &[String]) {
    use siftshot::rawdev::{demosaic, sensor};
    let _ = tracing_subscriber::fmt().with_max_level(tracing::Level::DEBUG).with_target(false).without_time().try_init();
    let cache = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("SIFTSHOT_RAWDEV_CACHE", cache.path()) };
    for f in files {
        let p = Path::new(f);
        println!("== {}", p.file_name().unwrap().to_string_lossy());
        let m = span("sensor::read (craft-raw: file → mosaic)", || sensor::read(p).unwrap());
        let half = demosaic::Developer::new(&m, demosaic::Mode::Quads, 0);
        let _ = span("quad rows (the fit's copy)", || half.rows(0, half.height));
        let sp = demosaic::Developer::new(&m, demosaic::Mode::Half, 2);
        let _ = span("half size rows (superpixel, chroma NR)", || sp.rows(0, sp.height));
        let full = demosaic::Developer::new(&m, demosaic::Mode::Full, 0);
        let _ = span("full size rows, no chroma NR", || full.rows(0, full.height));
        let full2 = demosaic::Developer::new(&m, demosaic::Mode::Full, 2);
        let lin = span("full size rows, chroma NR r=2", || full2.rows(0, full2.height));
        let d =
            span("develop_with FULL (fit included)", || rawdev::develop_with(p, siftshot::develop::FULL, Some(Route::CraftRaw)).unwrap());
        let _ = span("develop_with FULL (fit cached)", || rawdev::develop_with(p, siftshot::develop::FULL, Some(Route::CraftRaw)).unwrap());
        let _ = span("  model.apply over the full frame (1 thread)", || {
            lin.as_chunks::<3>().0.iter().map(|p| d.model.apply(*p)[1]).sum::<f32>()
        });
        let half_px = (m.w.max(m.h) / 2) as u32;
        let hd = span("develop_with half size (fit cached)", || rawdev::develop_with(p, half_px, Some(Route::CraftRaw)).unwrap());
        let o = siftshot::media::read_meta(p).map(|m| m.orientation).unwrap_or(1);
        let edit = Edit::default();
        let img = span("render_decoded full (lens, no edit)", || {
            render_decoded(p, Decoded { image: d.image, orientation: o, developed: true, gain: None }, &edit)
        });
        let _ = span("encode_jpeg q88 full", || siftshot::preview::encode_jpeg(&img, 88).unwrap());
        let himg = span("render_decoded half (lens, no edit)", || {
            render_decoded(p, Decoded { image: hd.image, orientation: o, developed: true, gain: None }, &edit)
        });
        let _ = span("encode_jpeg q88 half", || siftshot::preview::encode_jpeg(&himg, 88).unwrap());
        let _ = span("render_sized 8192 (fit cached, all of it)", || {
            siftshot::develop::render_sized(p, &edit, &siftshot::develop::export::Size::LongEdge { px: 8192 }).unwrap()
        });
        let _ = span("render_sized 2560 (fit cached, all of it)", || {
            siftshot::develop::render_sized(p, &edit, &siftshot::develop::export::Size::LongEdge { px: 2560 }).unwrap()
        });
    }
}

fn preview(files: &[String]) {
    let cache = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("SIFTSHOT_RAWDEV_CACHE", cache.path()) };
    let open = |p: &Path| {
        let d = siftshot::develop::decode_for_render(p, 2560).unwrap();
        assert!(d.developed);
        siftshot::preview::encode_jpeg(&siftshot::preview::orient(d.image, d.orientation), 92).unwrap()
    };
    let mut sums = [0f64; 3];
    for f in files {
        let p = Path::new(f);
        let mut t = [0f64; 3];
        for (i, slot) in t.iter_mut().enumerate() {
            if i == 1 {
                // The fit stays, the developed pictures go (as after an export at full size).
                for e in std::fs::read_dir(cache.path()).unwrap().flatten() {
                    let half = e.path().join("half");
                    let _ = std::fs::remove_dir_all(half);
                }
            }
            let s = Instant::now();
            let _ = open(p);
            *slot = s.elapsed().as_secs_f64();
        }
        println!(
            "{}: first {:.0} ms, fit cached {:.0} ms, again {:.0} ms",
            p.file_name().unwrap().to_string_lossy(),
            t[0] * 1e3,
            t[1] * 1e3,
            t[2] * 1e3
        );
        for i in 0..3 {
            sums[i] += t[i];
        }
    }
    let n = files.len() as f64;
    println!("mean: first {:.0} ms, fit cached {:.0} ms, again {:.0} ms", sums[0] / n * 1e3, sums[1] / n * 1e3, sums[2] / n * 1e3);
}

fn survey(args: &[String]) {
    let cache = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("SIFTSHOT_RAWDEV_CACHE", cache.path()) };
    let mut files: Vec<PathBuf> = vec![];
    for a in args {
        let p = PathBuf::from(a);
        if p.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(&p).unwrap().flatten().map(|e| e.path()).collect();
            v.sort();
            files.extend(v.into_iter().filter(|f| siftshot::media::classify(f) == Some(siftshot::media::Kind::Raw)));
        } else {
            files.push(p);
        }
    }
    for p in &files {
        let name = p.file_name().unwrap().to_string_lossy();
        let kind = rawdev::sensor::sony_kind(p).unwrap_or_else(|| "not Sony".into());
        println!("== {name}: {kind}");
        let mosaic = rawdev::sensor::read(p);
        let jpeg = siftshot::preview::embedded_jpeg(p)
            .and_then(|b| siftshot::preview::jpeg_size(&b))
            .filter(|s| s.0.max(s.1) >= 1024)
            .or_else(|| siftshot::preview::jpeg_size(&craft_raw::embedded_jpeg_preview(&std::fs::read(p).ok()?)?));
        match &mosaic {
            Some(m) => {
                let frame = match jpeg {
                    Some((jw, jh)) if (jw as usize, jh as usize) == (m.w, m.h) => format!("camera JPEG {jw}x{jh}: same frame"),
                    Some((jw, jh)) if jw.max(jh) as usize * 10 < m.w.max(m.h) * 9 => {
                        let a = (m.w as f32 / m.h as f32) / (jw as f32 / jh as f32) - 1.0;
                        format!("camera JPEG {jw}x{jh} (reduced): aspect {:+.2}%", a * 100.0)
                    }
                    Some((jw, jh)) => format!("camera JPEG {jw}x{jh}: FRAME DIFFERS"),
                    None => "no camera JPEG".into(),
                };
                let what = if m.rgb { "linear RGB (no demosaic)" } else { "Bayer mosaic" };
                println!("   decoded: {what}, crop ({}, {}) {}x{}, white {}; {frame}", m.ox, m.oy, m.w, m.h, m.white);
            }
            None => {
                println!("   not decoded by craft-raw's route{}", jpeg.map(|(w, h)| format!(" (camera JPEG {w}x{h})")).unwrap_or_default())
            }
        }
        let t = Instant::now();
        match rawdev::develop_with(p, 2048, None) {
            Some(d) => println!(
                "   developed by {:?} in {:.0} ms ({}x{} at 2048): camera match ΔE00 {:.2} / ΔE76 {:.2}",
                d.route,
                t.elapsed().as_secs_f64() * 1e3,
                d.image.width(),
                d.image.height(),
                d.model.fit_de00,
                d.model.fit_de
            ),
            None => println!("   not developed: the app uses the camera's picture"),
        }
    }
}

fn identity(dir: &Path, files: &[String]) {
    let cache = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("SIFTSHOT_RAWDEV_CACHE", cache.path()) };
    std::fs::create_dir_all(dir).unwrap();
    let mut worst = 0u8;
    for f in files {
        let p = Path::new(f);
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let d = rawdev::develop_with(p, siftshot::develop::FULL, Some(Route::CraftRaw)).unwrap();
        let o = siftshot::media::read_meta(p).map(|m| m.orientation).unwrap_or(1);
        let r = render_decoded(p, Decoded { image: d.image.clone(), orientation: o, developed: true, gain: None }, &Edit::default());
        for (tag, img) in [("develop", &d.image), ("render", &r)] {
            let file = dir.join(format!("{name}_{tag}.rgb"));
            let head = format!("{}x{}\n", img.width(), img.height());
            let size = head.trim();
            match std::fs::read(&file) {
                Err(_) => {
                    std::fs::write(&file, [head.as_bytes(), img.as_raw()].concat()).unwrap();
                    println!("{name} {tag}: reference written ({size})");
                }
                Ok(b) => {
                    let Some(body) = b.strip_prefix(head.as_bytes()) else {
                        println!("{name} {tag}: SIZE DIFFERS (now {size})");
                        worst = 255;
                        continue;
                    };
                    let (mut max, mut sum, mut off) = (0u8, 0u64, 0usize);
                    for (a, b) in body.iter().zip(img.as_raw()) {
                        let d = a.abs_diff(*b);
                        max = max.max(d);
                        sum += d as u64;
                        off += (d > 1) as usize;
                    }
                    worst = worst.max(max);
                    println!(
                        "{name} {tag}: max diff {max}/255, mean {:.5}, values off by more than 1: {off}",
                        sum as f64 / body.len() as f64
                    );
                }
            }
        }
    }
    println!("worst difference: {worst}/255{}", if worst <= 1 { " (within 1/255)" } else { " (OVER 1/255)" });
    assert!(worst <= 1, "full-size pictures changed");
}

fn main() {
    // SIFTSHOT_LOG=debug|info|warn: the develop's own log (why a route refused a file, step times).
    if let Some(level) = std::env::var("SIFTSHOT_LOG").ok().and_then(|l| l.parse::<tracing_subscriber::filter::LevelFilter>().ok()) {
        let _ = tracing_subscriber::fmt().with_max_level(level).with_writer(std::io::stderr).try_init();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--profile") => return profile(&args[1..]),
        Some("--identity") => return identity(Path::new(&args[1]), &args[2..]),
        Some("--preview") => return preview(&args[1..]),
        Some("--survey") => return survey(&args[1..]),
        _ => {}
    }
    let out = PathBuf::from(&args[0]);
    // A fresh fit cache per run, so the times include fitting (a second develop is timed from the cache).
    let cache = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("SIFTSHOT_RAWDEV_CACHE", cache.path()) };
    std::fs::create_dir_all(&out).unwrap();
    // RAWDEV_MAX=<px>: develop at that long edge instead of full size.
    let full = std::env::var("RAWDEV_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(siftshot::develop::FULL);
    // RAWDEV_LENS_OFF=1: compare without any lens correction (the raw base against the camera's picture).
    let edit = if std::env::var("RAWDEV_LENS_OFF").is_ok() {
        Edit { lens: siftshot::lens::LensMode::Off, ..Edit::default() }
    } else {
        Edit::default()
    };
    for f in &args[1..] {
        let p = Path::new(f);
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let o = siftshot::media::read_meta(p).map(|m| m.orientation).unwrap_or(1);
        let t = Instant::now();
        // The camera's picture as Siftshot shows it, else (CR2's strip, CR3, RAF, RW2, ORF) craft-raw's.
        let cam =
            siftshot::preview::decode_unoriented(p, full, full).map(|c| c.0).filter(|c| c.width().max(c.height()) >= 1024).or_else(|| {
                let b = craft_raw::embedded_jpeg_preview(&std::fs::read(p).ok()?)?;
                siftshot::preview::decode_jpeg(&b, full)
            });
        let Some(cam) = cam else {
            println!("== {name}: no camera picture");
            continue;
        };
        let t_cam = t.elapsed();
        let old = render_decoded(p, Decoded { image: cam, orientation: o, developed: false, gain: None }, &edit);
        println!(
            "== {name} ({}x{}, orientation {o}); camera picture decoded in {:.0} ms",
            old.width(),
            old.height(),
            t_cam.as_secs_f64() * 1e3
        );
        // RAWDEV_CROP=<x>,<y> (fractions of the frame): also a 100% crop (640×640) there.
        let crop_at: Option<(f32, f32)> = std::env::var("RAWDEV_CROP").ok().and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        });
        let save = |tag: &str, img: &image::RgbImage| {
            let small = siftshot::preview::fit(img.clone(), 1600);
            std::fs::write(out.join(format!("{name}_{tag}.jpg")), siftshot::preview::encode_jpeg(&small, 90).unwrap()).unwrap();
            if let Some((x, y)) = crop_at {
                let (w, h) = img.dimensions();
                let (cx, cy) = (((x * w as f32) as u32).clamp(320, w - 320) - 320, ((y * h as f32) as u32).clamp(320, h - 320) - 320);
                let c = image::imageops::crop_imm(img, cx, cy, 640, 640).to_image();
                std::fs::write(out.join(format!("{name}_{tag}_crop.jpg")), siftshot::preview::encode_jpeg(&c, 95).unwrap()).unwrap();
            }
        };
        save("camera", &old);
        let lo = luma(&old);
        let routes: &[Route] = if cfg!(target_os = "macos") { &[Route::CoreImage, Route::CraftRaw] } else { &[Route::CraftRaw] };
        for &route in routes {
            let t = Instant::now();
            let Some(d) = rawdev::develop_with(p, full, Some(route)) else {
                println!("  {route:?}: couldn't develop");
                continue;
            };
            let t_dev = t.elapsed();
            let t2 = Instant::now();
            let _ = rawdev::develop_with(p, full, Some(route));
            let t_cached = t2.elapsed();
            let m = &d.model;
            let new = render_decoded(p, Decoded { image: d.image, orientation: o, developed: true, gain: None }, &edit);
            let t_all = t.elapsed();
            // Below full size the two can round a pixel apart, and a reduced preview (Sony's 1616×1080)
            // isn't quite the frame's aspect: compare at the camera picture's size.
            let aspect = |i: &image::RgbImage| i.width() as f32 / i.height() as f32;
            assert!((aspect(&new) / aspect(&old) - 1.0).abs() < 0.005, "same frame");
            let new = if new.dimensions() == old.dimensions() {
                new
            } else {
                siftshot::preview::resize(&new, old.width(), old.height(), fast_image_resize::FilterType::Box)
            };
            save(&format!("{route:?}").to_lowercase(), &new);
            let s = compare(&old, &new);
            println!(
                "  {route:?}: developed in {:.0} ms ({:.0} ms with the fit cached), +lens {:.0} ms; fit vs camera JPEG at fit size (unclipped): ΔE00 {:.2} / ΔE76 {:.2}; matrix {:?}",
                t_dev.as_secs_f64() * 1e3,
                t_cached.as_secs_f64() * 1e3,
                (t_all - t_dev).as_secs_f64() * 1e3,
                m.fit_de00,
                m.fit_de,
                m.m.map(|r| r.map(|v| (v * 1000.0).round() / 1000.0))
            );
            println!("    skin: {}\n    mid-grey: {}\n    all: {}", mean(s.skin), mean(s.grey), mean(s.all));
            let bands: Vec<String> = s
                .bands
                .iter()
                .enumerate()
                .filter(|(_, b)| b.1 > 200.0)
                .map(|(i, b)| format!("L*{}-{}: {:+.2}", i * 10, i * 10 + 10, b.0 / b.1))
                .collect();
            println!("    tone (new L* − camera L*): {}", bands.join(", "));
            let centre: Vec<String> = s
                .centre
                .iter()
                .enumerate()
                .filter(|(_, b)| b.1 > 200.0)
                .map(|(i, b)| format!("L*{}-{}: {:+.2}", i * 10, i * 10 + 10, b.0 / b.1))
                .collect();
            println!("    tone in the centre: {}", centre.join(", "));
            // The tone curve: display value at stops around the mid-grey (where the curve gives 0.46).
            let mid = (0..16384).map(|i| m.xmax * (i as f32 / 16383.0).powi(2)).find(|&x| m.curve(x) >= 0.46).unwrap_or(1.0);
            let curve: Vec<String> = (-6..=3).map(|k| format!("{k:+}EV {:.0}", m.curve(mid * 2f32.powi(k)) * 255.0)).collect();
            println!("    fitted curve (8-bit at stops from mid-grey): {}", curve.join(", "));
            let ln = luma(&new);
            let (w, h) = (old.width() as usize, old.height() as usize);
            let places = [
                (w / 2, h / 2, "centre"),
                (w / 6, h / 6, "top left"),
                (w * 5 / 6, h / 6, "top right"),
                (w / 6, h * 5 / 6, "bottom left"),
                (w * 5 / 6, h * 5 / 6, "bottom right"),
            ];
            // In each place, the most detailed patch nearby (block matching needs texture).
            let energy = |cx: usize, cy: usize| {
                let mut e = 0f32;
                for y in (cy - 96..cy + 96).step_by(3) {
                    for x in (cx - 96..cx + 96).step_by(3) {
                        e += (lo[y * w + x + 1] - lo[y * w + x]).abs() + (lo[(y + 1) * w + x] - lo[y * w + x]).abs();
                    }
                }
                e
            };
            let shifts: Vec<String> = places
                .iter()
                .map(|&(x0, y0, n)| {
                    let mut best = (0f32, x0, y0);
                    for j in -3i32..=3 {
                        for i in -3i32..=3 {
                            let (x, y) = ((x0 as i32 + i * w as i32 / 40) as usize, (y0 as i32 + j * h as i32 / 40) as usize);
                            let e = energy(x.clamp(110, w - 110), y.clamp(110, h - 110));
                            if e > best.0 {
                                best = (e, x.clamp(110, w - 110), y.clamp(110, h - 110));
                            }
                        }
                    }
                    let (x, y) = (best.1, best.2);
                    let (dx, dy, conf) = shift(&lo, &ln, w, h, x, y, 6);
                    format!("{n} ({dx:+.2}, {dy:+.2}) px [contrast {conf:.1}]")
                })
                .collect();
            println!("    geometry (new − camera): {}", shifts.join("; "));
        }
    }
}
