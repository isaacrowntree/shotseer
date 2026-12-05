//! Evaluating culling's face checks and best-frame rule. Reads photos only; caches go where
//! `--cache` says (keep them out of the library). Commands and results: docs/research/faces.md.
//!
//! ```text
//! cargo run --release --example faceeval -- eyes <CEW dir> [--engine vision|onnx] [--tsv out.tsv]
//!     Closed Eyes in the Wild (warped 100×100 faces in ClosedFace/ OpenFace/): precision and
//!     recall of "eyes closed" at the shipped threshold, ROC AUC of the closure score, the best
//!     threshold, and (Vision) the eye aspect ratios of open and shut eyes for calibration.
//! cargo run --release --example faceeval -- agree <photo dir> [n]
//!     Vision vs ONNX on the same photos (needs SIFTSHOT_MODELS with the ONNX runtime and face
//!     models): faces found, closure and pitch agreement on main faces, eyes-closed verdicts, speed.
//! cargo run --release --example faceeval -- bursts <library> --cache <file> [--days N] [--engine …]
//!     taste/evaluate.py's protocol on a real library with its export record
//!     (`.siftshot/exports.tsv`, from `siftshot picks`): agreement of each rule's best-of-burst
//!     with the exported frame on mixed bursts, false-reject rates of exported frames, and the
//!     share of each shoot you keep.
//! cargo run --release --example faceeval -- speed <scratch dir> [n] [faces dir]
//!     Timings on this machine: n synthetic 7008×4672 JPEGs (a Sony A7 V's size) written to the
//!     scratch dir, with faces from `faces dir` (e.g. CEW OpenFace) pasted in; culling's measure
//!     without faces, with each face engine, and the dust pass over the folder.
//! cargo run --release --example faceeval -- cull <photo dir> [--engine vision|onnx|none]
//!     The whole cull of a folder as the app runs it (fresh cache, all cores): seconds per 1,000 shots.
//! cargo run --release --example faceeval -- signals <list.tsv> <out.tsv> [--engine vision|onnx]
//!     Every culling signal for the images listed (one path per line, first column): sharpness,
//!     exposure, detail, Vision aesthetics, and the largest face's capture quality, sharpness and
//!     closure; for comparing with human quality scores (docs/research/taste/iqa.py).
//! cargo run --release --example faceeval -- scores <list.tsv> <out.tsv> [--engine vision|onnx]
//!     Every detection at any confidence (one row per face: confidence, box, eyes, sharpness),
//!     for choosing an engine's cutoff (docs/research/faces.md, "Detector confidence").
//! `eyes` and `sizes` take `--min-score <v>` to try another cutoff for Vision (the shipped one
//! otherwise; ONNX always keeps its own).
//! ```
//! ONNX on a Mac: `SIFTSHOT_FACES=onnx SIFTSHOT_MODELS=<dir with libonnxruntime.dylib and the
//! three .onnx files>`.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use siftshot::cull::{self, Options, Signals};
use siftshot::faces::{Engine, Face, main_faces};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn arg(a: &[String], name: &str) -> Option<String> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).cloned()
}

fn engine(a: &[String]) -> Engine {
    let e = match arg(a, "--engine").as_deref() {
        Some("onnx") => Engine::load_onnx(),
        Some("vision") => Engine::load_vision(),
        _ => Engine::load(),
    };
    e.unwrap_or_else(|| panic!("{}", Engine::why_off().unwrap_or_else(|| "that engine isn't available here".into())))
}

/// The cutoff to evaluate `e` at: `--min-score` for Vision, else the engine's own.
fn min_score(e: &Engine, a: &[String]) -> f32 {
    let over = arg(a, "--min-score").and_then(|v| v.parse().ok()).filter(|_| e.id().starts_with("vision"));
    over.unwrap_or_else(|| e.min_score())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("eyes") => eyes(Path::new(&a[1]), &engine(&a), arg(&a, "--tsv"), &a),
        Some("scores") => scores(Path::new(&a[1]), Path::new(&a[2]), &engine(&a)),
        Some("agree") => agree(Path::new(&a[1]), a.get(2).and_then(|n| n.parse().ok()).unwrap_or(200)),
        Some("bursts") => bursts(Path::new(&a[1]), &a),
        Some("signals") => signals(Path::new(&a[1]), Path::new(&a[2]), &a),
        Some("cull") => cull_time(Path::new(&a[1]), &a),
        Some("sizes") => sizes(Path::new(&a[1]), a.get(2).and_then(|n| n.parse().ok()).unwrap_or(60), &a),
        Some("speed") => speed(Path::new(&a[1]), a.get(2).and_then(|n| n.parse().ok()).unwrap_or(30), a.get(3).map(PathBuf::from)),
        _ => eprintln!("usage: faceeval eyes|agree|bursts … (see the file's header)"),
    }
}

/// A tight 100 px face crop as a photo: grey margin, upscaled so the eyes are 60+ px apart
/// (the size culling judges eyes at).
fn as_photo(p: &Path) -> Option<image::RgbImage> {
    let img = image::open(p).ok()?.to_rgb8();
    let s = 3;
    let big = image::imageops::resize(&img, img.width() * s, img.height() * s, image::imageops::FilterType::CatmullRom);
    let mut canvas = image::RgbImage::from_pixel(big.width() * 2, big.height() * 2, image::Rgb([110, 110, 110]));
    image::imageops::overlay(&mut canvas, &big, (big.width() / 2) as i64, (big.height() / 2) as i64);
    Some(canvas)
}

/// The largest face, if any.
fn main_face(faces: &[Face]) -> Option<&Face> {
    faces.iter().max_by(|a, b| a.h.total_cmp(&b.h))
}

/// Area under the ROC curve: the chance a random positive scores above a random negative.
pub fn auc(pos: &[f32], neg: &[f32]) -> f32 {
    if pos.is_empty() || neg.is_empty() {
        return f32::NAN;
    }
    let mut wins = 0f64;
    for p in pos {
        for n in neg {
            wins += if p > n {
                1.0
            } else if p == n {
                0.5
            } else {
                0.0
            };
        }
    }
    (wins / (pos.len() * neg.len()) as f64) as f32
}

/// (precision, recall) of "score ≥ t" for positives `pos` among `pos` + `neg`.
pub fn pr_at(pos: &[f32], neg: &[f32], t: f32) -> (f32, f32) {
    let tp = pos.iter().filter(|v| **v >= t).count() as f32;
    let fp = neg.iter().filter(|v| **v >= t).count() as f32;
    (tp / (tp + fp).max(1.0), tp / (pos.len() as f32).max(1.0))
}

/// The threshold with the best F1, and that F1.
pub fn best_threshold(pos: &[f32], neg: &[f32]) -> (f32, f32) {
    let mut cand: Vec<f32> = pos.iter().chain(neg).copied().collect();
    cand.sort_by(|a, b| a.total_cmp(b));
    cand.dedup();
    cand.into_iter()
        .map(|t| {
            let (p, r) = pr_at(pos, neg, t);
            (t, if p + r > 0.0 { 2.0 * p * r / (p + r) } else { 0.0 })
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((f32::NAN, 0.0))
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() { f32::NAN } else { v[v.len() / 2] }
}

fn eyes(dir: &Path, engine: &Engine, tsv: Option<String>, a: &[String]) {
    let min = min_score(engine, a);
    use rayon::prelude::*;
    let mut rows = Vec::new();
    for (label, sub) in [(true, "ClosedFace"), (false, "OpenFace")] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join(sub)).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.sort();
        rows.extend(files.into_iter().map(|p| (label, p)));
    }
    let t = Instant::now();
    let res: Vec<(bool, PathBuf, Option<Face>)> = rows
        .par_iter()
        .map(|(label, p)| {
            let f = as_photo(p).and_then(|img| main_face(&engine.analyse_from(p, &img, min).ok()?.faces).cloned());
            (*label, p.clone(), f)
        })
        .collect();
    let secs = t.elapsed().as_secs_f32();
    if let Some(out) = tsv {
        let mut s = String::from("closed\tfile\tclosure\tear\tpitch\tquality\n");
        for (l, p, f) in &res {
            let o = |v: Option<f32>| v.map(|v| format!("{v:.4}")).unwrap_or_default();
            let f = f.as_ref();
            s += &format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                *l as u8,
                p.file_name().unwrap().to_string_lossy(),
                o(f.and_then(|f| f.closed)),
                o(f.and_then(|f| f.ear)),
                o(f.and_then(|f| f.pitch)),
                o(f.and_then(|f| f.quality))
            );
        }
        std::fs::write(out, s).unwrap();
    }
    let judged = |closed: bool| -> Vec<f32> { res.iter().filter(|r| r.0 == closed).filter_map(|r| r.2.as_ref()?.closed).collect() };
    let (pos, neg) = (judged(true), judged(false));
    let found = |closed: bool| res.iter().filter(|r| r.0 == closed && r.2.is_some()).count();
    let n = |closed: bool| res.iter().filter(|r| r.0 == closed).count();
    println!("engine {} at confidence {min}  ({:.1} ms per face on all cores)", engine.id(), 1000.0 * secs / res.len() as f32);
    println!("faces found: closed {}/{}  open {}/{}", found(true), n(true), found(false), n(false));
    println!("eyes judged: closed {}  open {}", pos.len(), neg.len());
    let shipped = Options::default().eyes_closed;
    let (p, r) = pr_at(&pos, &neg, shipped);
    println!("at the shipped threshold {shipped}: precision {:.1}%  recall {:.1}%", 100.0 * p, 100.0 * r);
    println!(
        "open eyes flagged closed (false rejects): {:.1}%",
        100.0 * neg.iter().filter(|v| **v >= shipped).count() as f32 / neg.len().max(1) as f32
    );
    let (bt, f1) = best_threshold(&pos, &neg);
    println!("closure AUC {:.3}; best F1 {:.3} at {:.2}", auc(&pos, &neg), f1, bt);
    let ear = |closed: bool| -> Vec<f32> { res.iter().filter(|r| r.0 == closed).filter_map(|r| r.2.as_ref()?.ear).collect() };
    let (mut ec, mut eo) = (ear(true), ear(false));
    if !ec.is_empty() {
        let (bt, f1) = best_threshold(&eo, &ec); // open eyes have the larger ratio
        println!(
            "eye aspect ratio: closed median {:.3}, open median {:.3}; best split {:.3} (F1 {:.3}); AUC {:.3}",
            median(&mut ec),
            median(&mut eo),
            bt,
            f1,
            auc(&eo, &ec)
        );
    }
}

fn agree(dir: &Path, n: usize) {
    let (Some(v), Some(o)) = (Engine::load_vision(), Engine::load_onnx()) else {
        eprintln!("needs both engines: Vision (macOS) and ONNX (SIFTSHOT_MODELS with the runtime and face models)");
        return;
    };
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| matches!(siftshot::media::classify(p), Some(siftshot::media::Kind::Raw | siftshot::media::Kind::Jpeg)))
        .collect();
    files.sort();
    files.truncate(n);
    let (mut tv, mut to) = (0f32, 0f32);
    let (mut nv, mut no, mut both) = (0, 0, 0);
    let (mut verdict_same, mut verdict_n) = (0, 0);
    let mut pairs: Vec<(f32, f32)> = vec![];
    let mut pitch: Vec<(f32, f32)> = vec![];
    for p in &files {
        let Some(img) = siftshot::preview::decode_at_least(p, 1024) else { continue };
        let t = Instant::now();
        let Ok(a) = v.analyse(p, &img) else { continue };
        tv += t.elapsed().as_secs_f32();
        let t = Instant::now();
        let Ok(b) = o.analyse(p, &img) else { continue };
        to += t.elapsed().as_secs_f32();
        let aspect = img.width() as f32 / img.height() as f32;
        let (ma, mb) = (main_faces(&a.faces, aspect), main_faces(&b.faces, aspect));
        nv += ma.len();
        no += mb.len();
        for &i in &ma {
            let fa = &a.faces[i];
            let Some(fb) = mb.iter().map(|&j| &b.faces[j]).find(|fb| iou(fa, fb) > 0.3) else { continue };
            both += 1;
            if let (Some(x), Some(y)) = (fa.closed, fb.closed) {
                pairs.push((x, y));
                verdict_n += 1;
                verdict_same += ((x >= 0.5) == (y >= 0.5)) as usize;
            }
            if let (Some(x), Some(y)) = (fa.pitch, fb.pitch) {
                pitch.push((x, y));
            }
        }
    }
    let k = files.len().max(1) as f32;
    println!("{} photos; Vision {:.1} ms/photo, ONNX {:.1} ms/photo (one thread each)", files.len(), 1000.0 * tv / k, 1000.0 * to / k);
    println!("main faces: Vision {nv}, ONNX {no}, both {both}");
    println!("eyes-closed verdicts agree on {verdict_same} of {verdict_n} faces judged by both; closure r = {:.3}", pearson(&pairs));
    println!("pitch r = {:.3} over {} faces (Vision vs mesh)", pearson(&pitch), pitch.len());
}

fn speed(dir: &Path, n: usize, faces: Option<PathBuf>) {
    use rayon::prelude::*;
    std::fs::create_dir_all(dir).unwrap();
    let crops: Vec<image::RgbImage> = faces
        .map(|d| {
            let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect();
            v.sort();
            v.into_iter().take(64).filter_map(|p| image::open(p).ok().map(|i| i.to_rgb8())).collect()
        })
        .unwrap_or_default();
    let paths: Vec<PathBuf> = (0..n)
        .into_par_iter()
        .map(|k| {
            let p = dir.join(format!("DSC{k:05}.JPG"));
            if !p.exists() {
                let mut img = siftshot::testkit::picture(k as u64, 7008, 4672);
                // One to three people per photo, faces 300–700 px tall (a portrait to a group).
                for j in 0..(1 + k % 3) {
                    if let Some(c) = crops.get((k * 3 + j) % crops.len().max(1)) {
                        let side = 300 + ((k * 7 + j * 131) % 400) as u32;
                        let f = image::imageops::resize(c, side, side, image::imageops::FilterType::CatmullRom);
                        image::imageops::overlay(&mut img, &f, 800 + (j as i64) * 2000, 1200 + ((k % 5) as i64) * 300);
                    }
                }
                let jpg = siftshot::preview::encode_jpeg(&img, 90).unwrap();
                let taken = format!("2026:11:27 10:{:02}:{:02}", k / 60, k % 60);
                std::fs::write(&p, siftshot::testkit::with_exif(&jpg, &taken)).unwrap();
            }
            p
        })
        .collect();
    let time = |name: &str, f: &(dyn Fn(&Path) + Sync)| {
        let t = Instant::now();
        f(&paths[0]); // warm up (model loads)
        let one = Instant::now();
        for p in paths.iter().take(10) {
            f(p);
        }
        let one = one.elapsed().as_secs_f32() / 10.0f32.min(paths.len() as f32);
        let all = Instant::now();
        paths.par_iter().for_each(|p| f(p));
        let all = all.elapsed().as_secs_f32() / paths.len() as f32;
        let _ = t;
        println!("{name:34} {:7.1} ms one thread   {:6.1} ms per photo on all cores", 1000.0 * one, 1000.0 * all);
    };
    println!("{} photos 7008×4672, {} threads", paths.len(), rayon::current_num_threads());
    time("decode + measure, no faces", &|p| drop(cull::measure_with(p, None)));
    for (name, e) in [("Vision", Engine::load_vision()), ("ONNX", Engine::load_onnx())] {
        let Some(e) = e else {
            println!("{name}: not available here");
            continue;
        };
        time(&format!("decode + measure + faces ({name})"), &|p| drop(cull::measure_with(p, Some(&e))));
        let imgs: Vec<_> = paths.iter().take(20).filter_map(|p| siftshot::preview::decode_at_least(p, 1024).map(|i| (p, i))).collect();
        let t = Instant::now();
        let mut found = 0;
        for (p, img) in &imgs {
            found += e.analyse(p, img).map(|s| s.faces.len()).unwrap_or(0);
        }
        let fa = t.elapsed().as_secs_f32() / imgs.len() as f32;
        let small: Vec<_> = imgs.iter().map(|(_, i)| siftshot::preview::fit(i.clone(), 1024)).collect();
        let t = Instant::now();
        for i in &small {
            drop(e.scene(i));
        }
        let sc = t.elapsed().as_secs_f32() / small.len() as f32;
        #[cfg(target_os = "macos")]
        if name == "Vision" {
            let t = Instant::now();
            for (_, img) in &imgs {
                drop(siftshot::faces::vision::detect(img));
            }
            println!(
                "  Vision detection alone (whole + 9 tiles, landmarks): {:.1} ms",
                1000.0 * t.elapsed().as_secs_f32() / imgs.len() as f32
            );
        }
        println!(
            "  {name}: faces alone {:.1} ms, scene scores alone {:.1} ms (one thread); {found} faces in {} photos",
            1000.0 * fa,
            1000.0 * sc,
            imgs.len()
        );
    }
    let state = dir.join("state");
    let t = Instant::now();
    let d = siftshot::dust::day(dir, Some(&state), false).unwrap();
    let s = t.elapsed().as_secs_f32();
    println!(
        "dust over the folder: {:.2} s ({:.0} ms per photo), {} specks",
        s,
        1000.0 * s / paths.len() as f32,
        d.bodies.iter().map(|b| b.specks.len()).sum::<usize>()
    );
}

fn scores(list: &Path, out: &Path, engine: &Engine) {
    use rayon::prelude::*;
    let files: Vec<PathBuf> = std::fs::read_to_string(list)
        .unwrap()
        .lines()
        .filter_map(|l| l.split('\t').next())
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    let t = Instant::now();
    let rows: Vec<String> = files
        .par_iter()
        .flat_map_iter(|p| {
            let o = |v: Option<f32>| v.map(|v| format!("{v:.4}")).unwrap_or_default();
            let set = siftshot::preview::decode_at_least(p, 1024).and_then(|img| engine.analyse_from(p, &img, 0.0).ok()).map(|s| s.faces);
            let faces = set.unwrap_or_default();
            let largest = faces.iter().map(|f| f.h).fold(0.0, f32::max);
            faces
                .into_iter()
                .map(|f| {
                    format!(
                        "{}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{}\t{}\t{}\t{}\t{}",
                        p.display(),
                        f.score,
                        f.x,
                        f.y,
                        f.w,
                        f.h,
                        (f.h >= largest) as u8,
                        o(f.closed),
                        o(f.sharpness),
                        o(f.quality),
                        f.eye_px
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let head = "file\tscore\tx\ty\tw\th\tlargest\tclosure\tsharpness\tquality\teye_px\n";
    std::fs::write(out, head.to_string() + &rows.join("\n") + "\n").unwrap();
    println!("{} images, {} faces, engine {}, {:.1} s", files.len(), rows.len(), engine.id(), t.elapsed().as_secs_f32());
}

fn signals(list: &Path, out: &Path, a: &[String]) {
    use rayon::prelude::*;
    let files: Vec<PathBuf> = std::fs::read_to_string(list)
        .unwrap()
        .lines()
        .filter_map(|l| l.split('\t').next())
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    let engine = engine(a);
    let t = Instant::now();
    let rows: Vec<String> = files
        .par_iter()
        .map(|p| {
            let o = |v: Option<f32>| v.map(|v| format!("{v:.5}")).unwrap_or_default();
            let Some(s) = cull::measure_with(p, Some(&engine)) else { return format!("{}\t\t\t\t\t\t\t\t\t\t", p.display()) };
            let faces = s.faces.as_ref().map(|f| f.faces.clone()).unwrap_or_default();
            let big = faces.iter().max_by(|a, b| a.h.total_cmp(&b.h));
            let sc = s.scene.clone().unwrap_or_default();
            format!(
                "{}\t{:.3}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{}\t{}\t{}\t{}\t{}\t{}",
                p.display(),
                s.sharpness,
                s.brightness,
                s.clipped_dark,
                s.clipped_bright,
                s.detail,
                o(sc.aesthetic),
                sc.utility.map(|u| (u as u8).to_string()).unwrap_or_default(),
                faces.len(),
                o(big.and_then(|f| f.quality)),
                o(big.and_then(|f| f.sharpness)),
                o(big.and_then(|f| f.closed))
            )
        })
        .collect();
    let head = "file\tsharpness\tbrightness\tclipped_dark\tclipped_bright\tdetail\taesthetic\tutility\tfaces\tface_quality\tface_sharpness\tclosure\n";
    std::fs::write(out, head.to_string() + &rows.join("\n") + "\n").unwrap();
    println!(
        "{} images, engine {}, {:.1} ms each on all cores",
        files.len(),
        engine.id(),
        1000.0 * t.elapsed().as_secs_f32() / files.len().max(1) as f32
    );
}

fn cull_time(dir: &Path, a: &[String]) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| matches!(siftshot::media::classify(p), Some(siftshot::media::Kind::Raw | siftshot::media::Kind::Jpeg)))
        .collect();
    paths.sort();
    let engine = match arg(a, "--engine").as_deref() {
        Some("none") => None,
        _ => Some(engine(a)),
    };
    let cache_file = std::env::temp_dir().join(format!("faceeval-cull-{}.json", std::process::id()));
    let mut cache = cull::Cache::load_from(&cache_file);
    let t = Instant::now();
    let sig = cull::measure_all_with(&paths, &mut cache, engine.as_ref());
    let r = cull::analyse(&sig, &Options::default());
    let s = t.elapsed().as_secs_f32();
    let faces: usize = sig.iter().flatten().filter_map(|s| s.faces.as_ref()).map(|f| f.faces.len()).sum();
    println!(
        "{} shots, engine {}: {:.1} s ({:.1} s per 1,000 shots), {} faces, {} stacks, {} threads",
        paths.len(),
        engine.as_ref().map(|e| e.id()).unwrap_or_else(|| "none".into()),
        s,
        1000.0 * s / paths.len().max(1) as f32,
        faces,
        r.stacks.len(),
        rayon::current_num_threads()
    );
}

/// Small-face recall: faces from `dir` (tight crops, e.g. CEW OpenFace) pasted into a 1752×1168
/// picture at heights from 2% to 20% of its short side; how many each engine finds.
fn sizes(dir: &Path, n: usize, a: &[String]) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    files.truncate(n);
    let engines: Vec<(&str, Engine)> =
        [("Vision", Engine::load_vision()), ("ONNX", Engine::load_onnx())].into_iter().filter_map(|(k, e)| Some((k, e?))).collect();
    println!("{:>8} {}", "height", engines.iter().map(|(k, _)| format!("{k:>8}")).collect::<String>());
    for share in [0.02f32, 0.03, 0.04, 0.05, 0.07, 0.10, 0.15, 0.20] {
        let side = (1168.0 * share).round() as u32;
        let mut found = vec![0; engines.len()];
        for (k, f) in files.iter().enumerate() {
            let Ok(face) = image::open(f) else { continue };
            // The crop is the face from brows to chin: pad it so the head is `side` tall.
            let face = image::imageops::resize(&face.to_rgb8(), side, side, image::imageops::FilterType::CatmullRom);
            let mut img = siftshot::testkit::picture(k as u64, 1752, 1168);
            let (x, y) = (300 + (k as i64 * 97) % 1000, 200 + (k as i64 * 53) % 600);
            image::imageops::overlay(&mut img, &face, x, y);
            for (e, (_, eng)) in engines.iter().enumerate() {
                let set = eng.analyse_from(f, &img, min_score(eng, a)).unwrap();
                let cx = (x as f32 + side as f32 / 2.0) / 1752.0;
                let cy = (y as f32 + side as f32 / 2.0) / 1168.0;
                found[e] += set.faces.iter().any(|g| (g.x + g.w / 2.0 - cx).abs() < 0.03 && (g.y + g.h / 2.0 - cy).abs() < 0.04) as usize;
            }
        }
        println!(
            "{:>7.0}% {}",
            share * 100.0,
            found.iter().map(|c| format!("{:>7.0}%", 100.0 * *c as f32 / files.len() as f32)).collect::<String>()
        );
    }
}

fn iou(a: &Face, b: &Face) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    let i = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    i / (a.w * a.h + b.w * b.h - i).max(1e-6)
}

pub fn pearson(v: &[(f32, f32)]) -> f32 {
    let n = v.len() as f32;
    if n < 2.0 {
        return f32::NAN;
    }
    let (mx, my) = (v.iter().map(|p| p.0).sum::<f32>() / n, v.iter().map(|p| p.1).sum::<f32>() / n);
    let (mut sxy, mut sxx, mut syy) = (0f32, 0f32, 0f32);
    for (x, y) in v {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx).powi(2);
        syy += (y - my).powi(2);
    }
    sxy / (sxx * syy).sqrt().max(1e-9)
}

/// The rules compared on real bursts.
fn variants() -> Vec<(&'static str, Options, bool)> {
    let d = Options::default();
    vec![
        ("shipped, no faces", d.clone(), false),
        ("shipped + faces", d.clone(), true),
        ("faces, no aesthetics", Options { w_aesthetic: 0.0, ..d.clone() }, true),
        ("+ aesthetics 0.3", Options { w_aesthetic: 0.3, ..d.clone() }, true),
        ("+ face quality 0.3", Options { w_face_quality: 0.3, ..d.clone() }, true),
        ("+ both 0.15", Options { w_aesthetic: 0.15, w_face_quality: 0.15, ..d.clone() }, true),
        ("eyes 0.5, face 0.5", Options { w_eyes: 0.5, w_face: 0.5, ..d.clone() }, true),
    ]
}

/// Per day: the shot paths and which were exported.
fn bursts(library: &Path, a: &[String]) {
    let cache_file = PathBuf::from(arg(a, "--cache").expect("--cache <file> (outside the library)"));
    assert!(!cache_file.starts_with(library), "keep the cache out of the library");
    let max_days: usize = arg(a, "--days").and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    let exported = siftshot::picks::exported_originals(library);
    if exported.is_empty() {
        eprintln!("no export record: run `siftshot picks <library> <exports>` first");
        return;
    }
    let engine = engine(a);
    let mut cache = cull::Cache::load_from(&cache_file);
    let mut totals = Totals::new(variants().len());
    let mut share = vec![];
    let t = Instant::now();
    let mut shots_seen = 0;
    for day in siftshot::browse::days(library).into_iter().take(max_days) {
        let dir = library.join(&day.rel);
        let items = siftshot::browse::day_items(&dir);
        let paths: Vec<PathBuf> = siftshot::browse::shots_from(&items)
            .iter()
            .filter(|(_, f)| !f.iter().any(|i| i.kind.is_video()))
            .filter_map(|(_, f)| cull::primary(f))
            .collect();
        let picked: Vec<bool> = paths
            .iter()
            .map(|p| p.strip_prefix(library).map(|r| exported.contains(&r.to_string_lossy().replace('\\', "/"))).unwrap_or(false))
            .collect();
        if !picked.iter().any(|x| *x) {
            continue;
        }
        let with = cull::measure_all_with(&paths, &mut cache, Some(&engine));
        cache.save();
        shots_seen += paths.len();
        let without: Vec<Option<Signals>> = with.iter().cloned().map(|s| s.map(|s| Signals { faces: None, scene: None, ..s })).collect();
        share.push(picked.iter().filter(|x| **x).count() as f32 / paths.len() as f32);
        for (k, (_, o, faces)) in variants().iter().enumerate() {
            let sig = if *faces { &with } else { &without };
            totals.add(k, &cull::analyse(sig, o), &picked);
        }
    }
    let secs = t.elapsed().as_secs_f32();
    println!(
        "{shots_seen} shots on days with exports, {:.1} ms per shot (cached shots cost nothing)",
        1000.0 * secs / shots_seen.max(1) as f32
    );
    println!("engine {}", engine.id());
    println!("{:24} {:>8} {:>8} {:>12} {:>12} {:>12}", "rule", "bursts", "agree", "exp. blurry", "exp. eyes", "exp. soft");
    for (k, (name, _, _)) in variants().iter().enumerate() {
        totals.print(k, name);
    }
    share.sort_by(|a, b| a.total_cmp(b));
    if !share.is_empty() {
        println!(
            "share of a day you export: median {:.1}%, quartiles {:.1}–{:.1}% over {} days (the fixed rule assumes 15%)",
            100.0 * share[share.len() / 2],
            100.0 * share[share.len() / 4],
            100.0 * share[3 * share.len() / 4],
            share.len()
        );
    }
}

struct Totals {
    bursts: Vec<usize>,
    hits: Vec<f32>,
    exported: usize,
    blurry: Vec<usize>,
    eyes: Vec<usize>,
    soft: Vec<usize>,
}

impl Totals {
    fn new(n: usize) -> Totals {
        Totals { bursts: vec![0; n], hits: vec![0.0; n], exported: 0, blurry: vec![0; n], eyes: vec![0; n], soft: vec![0; n] }
    }
    fn add(&mut self, k: usize, r: &cull::Report, picked: &[bool]) {
        for st in &r.stacks {
            let n = st.members.iter().filter(|&&i| picked[i]).count();
            if n > 0 && n < st.members.len() {
                self.bursts[k] += 1;
                self.hits[k] += picked[st.best] as u8 as f32;
            }
        }
        if k == 0 {
            self.exported += picked.iter().filter(|x| **x).count();
        }
        for (i, v) in r.verdicts.iter().enumerate().filter(|(i, _)| picked[*i]) {
            let _ = i;
            self.blurry[k] += v.blurry as usize;
            self.eyes[k] += v.eyes_closed as usize;
            self.soft[k] += v.soft_face as usize;
        }
    }
    fn print(&self, k: usize, name: &str) {
        let pct = |x: f32, n: usize| 100.0 * x / n.max(1) as f32;
        println!(
            "{:24} {:>8} {:>7.1}% {:>11.1}% {:>11.1}% {:>11.1}%",
            name,
            self.bursts[k],
            pct(self.hits[k], self.bursts[k]),
            pct(self.blurry[k] as f32, self.exported),
            pct(self.eyes[k] as f32, self.exported),
            pct(self.soft[k] as f32, self.exported)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics() {
        assert_eq!(auc(&[0.9, 0.8], &[0.1, 0.2]), 1.0);
        assert_eq!(auc(&[0.5], &[0.5]), 0.5);
        assert_eq!(pr_at(&[0.9, 0.4], &[0.6, 0.1], 0.5), (0.5, 0.5));
        let (t, f1) = best_threshold(&[0.9, 0.8, 0.7], &[0.2, 0.75]);
        assert!(f1 > 0.8 && t <= 0.8, "{t} {f1}");
        assert!((pearson(&[(1.0, 2.0), (2.0, 4.0), (3.0, 6.1)]) - 1.0).abs() < 0.01);
    }

    /// The burst protocol on a throwaway library: two bursts, one exported frame each.
    #[test]
    fn bursts_protocol_scores_exported_frames() {
        let picked = [false, true, false, true];
        let mk = |t: i64, s: f32| {
            Some(Signals {
                sharpness: s,
                brightness: 0.4,
                clipped_dark: 0.0,
                clipped_bright: 0.0,
                detail: 0.2,
                dhash: 0,
                taken_ms: t,
                exposure_bias: None,
                exposure: None,
                aspect: 1.5,
                faces: None,
                scene: None,
            })
        };
        // Burst 1: the exported (second) frame is sharpest; burst 2: the exported frame is soft.
        let sig = vec![mk(0, 50.0), mk(300, 100.0), mk(20_000, 100.0), mk(20_300, 30.0)];
        let mut t = Totals::new(1);
        t.add(0, &cull::analyse(&sig, &Options::default()), &picked);
        assert_eq!(t.bursts[0], 2);
        assert_eq!(t.hits[0], 1.0);
        assert_eq!(t.exported, 2);
        assert_eq!(t.blurry[0], 1); // the soft exported frame is a false reject
    }
}
