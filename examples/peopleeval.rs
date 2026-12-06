//! Evaluating People (docs/research/people.md): face verification and clustering on a public
//! face-identity set laid out as LFW is (`<root>/<Name>/<Name>_0001.jpg`, plus `pairs.txt`),
//! speed and memory per route, and MLX ↔ ONNX Runtime agreement. Reads images only.
//!
//! ```text
//! cargo run --release --example peopleeval -- embed <lfw dir> <cache.json> [--model arcface|sface] [--limit N]
//!     Find, align and embed the face nearest each image's centre with the shipped pipeline
//!     (detector: SHOTSEER_FACES, route: SHOTSEER_EP=onnx for ONNX Runtime on a Mac); timings
//!     per stage and peak memory.
//! cargo run --release --example peopleeval -- verify <cache.json> <pairs.txt>
//!     LFW's 10-fold verification accuracy (threshold picked on 9 folds, tested on the 10th); a
//!     pair whose face wasn't found counts as wrong.
//! cargo run --release --example peopleeval -- cluster <cache.json> [--join 0.3,0.35,…]
//!     shotseer's clustering of every embedded face at each threshold: pairwise precision,
//!     recall and F1 against the identities, persons made, faces left unassigned.
//! cargo run --release --example peopleeval -- parity <lfw dir> [n] [--model …]
//!     The same n crops through MLX and ONNX Runtime (needs both here): cosine of each pair, and
//!     speed per face on each (batched and one at a time).
//! ```
//! A Mac with both routes: `SHOTSEER_MODELS=<dir with libonnxruntime.dylib, the face models and
//! the identity .onnx files>`.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use rayon::prelude::*;
use shotseer::people::{self, Model, Recognizer, cluster};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn arg(a: &[String], name: &str) -> Option<String> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).cloned()
}

fn model(a: &[String]) -> Model {
    match arg(a, "--model").as_deref() {
        Some("sface") => Model::SFace,
        _ => Model::ArcFace,
    }
}

#[cfg(not(unix))]
fn peak_mb() -> f64 {
    0.0 // getrusage is Unix's; Windows runs report no peak
}

#[cfg(unix)]
fn peak_mb() -> f64 {
    // SAFETY: rusage is plain integers: all-zero is a valid value.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `ru` is a valid, writable rusage for the call.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    // macOS reports bytes, Linux kilobytes.
    if cfg!(target_os = "macos") { ru.ru_maxrss as f64 / 1048576.0 } else { ru.ru_maxrss as f64 / 1024.0 }
}

fn images(root: &Path, limit: Option<usize>) -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("jpg")))
        .map(|e| (e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned(), e.into_path()))
        .collect();
    v.sort();
    if let Some(l) = limit {
        // Whole identities in order, so pairs within them stay.
        v.truncate(l);
    }
    v
}

/// The face nearest the picture's centre (LFW centres the named person).
fn centre_face(engine: &shotseer::faces::Engine, p: &Path) -> Option<image::RgbImage> {
    let img = image::open(p).ok()?.to_rgb8();
    let found = people::find(engine, &img).ok()?;
    let d = |f: &people::Found| (f.rect[0] + f.rect[2] / 2.0 - 0.5).powi(2) + (f.rect[1] + f.rect[3] / 2.0 - 0.5).powi(2);
    let f = found.into_iter().min_by(|a, b| d(a).total_cmp(&d(b)))?;
    // As stored: through the JPEG crop.
    people::decode_crop(&people::encode_crop(&f.crop))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Cache {
    model: String,
    backend: String,
    detector: String,
    rows: Vec<(String, Option<Vec<f32>>)>,
}

fn embed(root: &Path, out: &Path, a: &[String]) {
    let m = model(a);
    let engine = shotseer::faces::Engine::load().expect("no face detector");
    let mut rec = Recognizer::load(m).unwrap_or_else(|e| panic!("{e:#}"));
    let imgs = images(root, arg(a, "--limit").and_then(|n| n.parse().ok()));
    eprintln!("{} images, {} on {}, detector {}", imgs.len(), m.name(), rec.backend, engine.id());
    let t = Instant::now();
    let crops: Vec<Option<image::RgbImage>> = imgs.par_iter().map(|(_, p)| centre_face(&engine, p)).collect();
    let detect = t.elapsed().as_secs_f64();
    let found: Vec<image::RgbImage> = crops.iter().flatten().cloned().collect();
    let t = Instant::now();
    let vecs = rec.embed(&found).unwrap();
    let emb = t.elapsed().as_secs_f64();
    let mut it = vecs.into_iter();
    let rows: Vec<(String, Option<Vec<f32>>)> =
        imgs.iter().zip(&crops).map(|((rel, _), c)| (rel.clone(), c.as_ref().and_then(|_| it.next()))).collect();
    let n = found.len();
    println!(
        "{} images: faces in {} ({:.2}% missed); find+align {:.1} ms/image wall on all cores; embed {:.2} ms/face ({}); peak memory {:.0} MB",
        imgs.len(),
        n,
        100.0 * (imgs.len() - n) as f64 / imgs.len().max(1) as f64,
        1000.0 * detect / imgs.len().max(1) as f64,
        1000.0 * emb / n.max(1) as f64,
        rec.backend,
        peak_mb()
    );
    let c = Cache { model: rec.key.clone(), backend: rec.backend.clone(), detector: engine.id(), rows };
    std::fs::write(out, serde_json::to_vec(&c).unwrap()).unwrap();
}

fn load(p: &Path) -> Cache {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

fn cos(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn verify(cache: &Path, pairs: &Path) {
    let c = load(cache);
    let by: HashMap<String, Option<Vec<f32>>> = c.rows.into_iter().collect();
    let key = |name: &str, n: &str| format!("{name}/{name}_{:04}.jpg", n.parse::<u32>().unwrap());
    let text = std::fs::read_to_string(pairs).unwrap();
    let mut lines = text.lines();
    let head: Vec<usize> = lines.next().unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect();
    let (folds, per) = (head[0], head[1]);
    // (fold, same, score: None if a face is missing)
    let mut rows: Vec<(usize, bool, Option<f32>)> = Vec::new();
    for f in 0..folds {
        for k in 0..2 * per {
            let w: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
            let (a, b, same) =
                if w.len() == 3 { (key(w[0], w[1]), key(w[0], w[2]), true) } else { (key(w[0], w[1]), key(w[2], w[3]), false) };
            let _ = k;
            let s = match (by.get(&a).cloned().flatten(), by.get(&b).cloned().flatten()) {
                (Some(x), Some(y)) => Some(cos(&x, &y)),
                _ => None,
            };
            rows.push((f, same, s));
        }
    }
    let acc = |rs: &[&(usize, bool, Option<f32>)], t: f32| {
        rs.iter().filter(|(_, same, s)| s.is_some_and(|s| (s >= t) == *same)).count() as f64 / rs.len().max(1) as f64
    };
    let mut accs = vec![];
    let mut ts = vec![];
    for f in 0..folds {
        let train: Vec<&_> = rows.iter().filter(|r| r.0 != f).collect();
        let test: Vec<&_> = rows.iter().filter(|r| r.0 == f).collect();
        let t = (0..=200).map(|k| -0.2 + k as f32 * 0.006).max_by(|&x, &y| acc(&train, x).total_cmp(&acc(&train, y))).unwrap();
        ts.push(t);
        accs.push(acc(&test, t));
    }
    let mean = accs.iter().sum::<f64>() / folds as f64;
    let sd = (accs.iter().map(|a| (a - mean).powi(2)).sum::<f64>() / folds as f64).sqrt();
    let missing = rows.iter().filter(|r| r.2.is_none()).count();
    // The same protocol on pairs whose faces were both found (how good the vectors are).
    let found: Vec<(usize, bool, Option<f32>)> = rows.iter().filter(|r| r.2.is_some()).copied().collect();
    let mut fa = vec![];
    for f in 0..folds {
        let train: Vec<&_> = found.iter().filter(|r| r.0 != f).collect();
        let test: Vec<&_> = found.iter().filter(|r| r.0 == f).collect();
        let t = (0..=200).map(|k| -0.2 + k as f32 * 0.006).max_by(|&x, &y| acc(&train, x).total_cmp(&acc(&train, y))).unwrap();
        fa.push(acc(&test, t));
    }
    println!("  on the {} pairs with both faces found: {:.2}%", found.len(), 100.0 * fa.iter().sum::<f64>() / folds as f64);
    println!(
        "{} ({}): verification accuracy {:.2}% ± {:.2} over {folds} folds; thresholds {:.3}–{:.3}; {missing} pairs with a face not found",
        c.model,
        c.backend,
        100.0 * mean,
        100.0 * sd,
        ts.iter().copied().fold(f32::MAX, f32::min),
        ts.iter().copied().fold(f32::MIN, f32::max)
    );
}

fn cluster_eval(cache: &Path, a: &[String]) {
    let c = load(cache);
    let joins: Vec<f32> =
        arg(a, "--join").unwrap_or_else(|| "0.25,0.3,0.35,0.4,0.45,0.5,0.55".into()).split(',').map(|x| x.parse().unwrap()).collect();
    let rows: Vec<(String, Vec<f32>)> = c.rows.into_iter().filter_map(|(r, v)| Some((r, v?))).collect();
    let mut ids: HashMap<String, u32> = HashMap::new();
    let truth: Vec<u32> = rows
        .iter()
        .map(|(r, _)| {
            let n = ids.len() as u32;
            *ids.entry(r.split('/').next().unwrap().to_string()).or_insert(n)
        })
        .collect();
    // Photo order matters for an incremental method: shuffle deterministically (as photos arrive by date, not by name).
    let mut order: Vec<usize> = (0..rows.len()).collect();
    let mut s = 0x9e3779b97f4a7c15u64;
    for i in (1..order.len()).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        order.swap(i, (s % (i as u64 + 1)) as usize);
    }
    println!("{} ({} faces, {} identities)", c.model, rows.len(), ids.len());
    for j in joins {
        let items: Vec<cluster::Item> = order
            .iter()
            .map(|&k| cluster::Item { id: k as i64, vec: rows[k].1.clone(), person: None, quality: 1.0, not: vec![] })
            .collect();
        let t = Instant::now();
        let mut next = 0;
        let got = cluster::assign(&items, j, |_| {
            next += 1;
            next
        });
        let secs = t.elapsed().as_secs_f64();
        let tr: Vec<u32> = order.iter().map(|&k| truth[k]).collect();
        let (p, r, f) = cluster::pairwise_f1(&tr, &got);
        let left = got.iter().filter(|g| g.is_none()).count();
        println!(
            "  join {j:.2}: precision {:.1}%  recall {:.1}%  F1 {:.1}%  persons {next}  unassigned {left}  ({secs:.1} s)",
            100.0 * p,
            100.0 * r,
            100.0 * f
        );
    }
}

fn parity(root: &Path, n: usize, a: &[String]) {
    let m = model(a);
    let engine = shotseer::faces::Engine::load().expect("no face detector");
    let imgs = images(root, None);
    let step = (imgs.len() / n.max(1)).max(1);
    let crops: Vec<image::RgbImage> = imgs.iter().step_by(step).take(n).par_bridge().filter_map(|(_, p)| centre_face(&engine, p)).collect();
    let run = |ep: Option<&str>| {
        // SAFETY: set before the recognizer loads, on this thread only (no other threads read it now).
        unsafe {
            match ep {
                Some(v) => std::env::set_var("SHOTSEER_EP", v),
                None => std::env::remove_var("SHOTSEER_EP"),
            }
        }
        let mut rec = Recognizer::load(m).unwrap_or_else(|e| panic!("{e:#}"));
        rec.embed(&crops[..crops.len().min(8)]).unwrap(); // warm up (kernels, allocations)
        let t = Instant::now();
        let v = rec.embed(&crops).unwrap();
        let batched = 1000.0 * t.elapsed().as_secs_f64() / crops.len() as f64;
        let t = Instant::now();
        for c in crops.iter().take(100) {
            rec.embed(std::slice::from_ref(c)).unwrap();
        }
        let single = 1000.0 * t.elapsed().as_secs_f64() / crops.len().min(100) as f64;
        println!(
            "  {}: {batched:.2} ms/face batched, {single:.2} ms/face one at a time; peak memory so far {:.0} MB",
            rec.backend,
            peak_mb()
        );
        v
    };
    println!("{} on {} crops", m.name(), crops.len());
    let mlx = run(None);
    let ort = run(Some("onnx"));
    let c: Vec<f32> = mlx.iter().zip(&ort).map(|(x, y)| cos(x, y)).collect();
    println!(
        "  MLX vs ONNX Runtime: cosine min {:.5}, mean {:.6}",
        c.iter().copied().fold(f32::MAX, f32::min),
        c.iter().sum::<f32>() / c.len().max(1) as f32
    );
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("embed") => embed(Path::new(&a[1]), Path::new(&a[2]), &a),
        Some("verify") => verify(Path::new(&a[1]), Path::new(&a[2])),
        Some("cluster") => cluster_eval(Path::new(&a[1]), &a),
        Some("landmarks") => {
            // Vision's 76 landmarks beside YuNet's five points, for faces both find (by box overlap).
            let (v, o) =
                (shotseer::faces::Engine::load_vision().expect("Vision"), shotseer::faces::Engine::load_onnx().expect("ONNX face models"));
            let rows: Vec<String> = images(Path::new(&a[1]), None)
                .par_iter()
                .filter_map(|(rel, p)| {
                    let img = image::open(p).ok()?.to_rgb8();
                    let (vf, of) = (v.identity_faces(&img).ok()?, o.identity_faces(&img).ok()?);
                    let mut out = vec![];
                    for f in &vf {
                        let lm = f.landmarks.as_ref().filter(|l| l.len() == 76)?;
                        let c = [f.rect[0] + f.rect[2] / 2.0, f.rect[1] + f.rect[3] / 2.0];
                        let g = of.iter().find(|g| {
                            (g.rect[0] + g.rect[2] / 2.0 - c[0]).abs() < f.rect[2] * 0.2
                                && (g.rect[1] + g.rect[3] / 2.0 - c[1]).abs() < f.rect[3] * 0.25
                        })?;
                        let nums: Vec<String> = lm
                            .iter()
                            .chain(g.pts5.as_ref()?.iter())
                            .flat_map(|q| [format!("{:.2}", q[0]), format!("{:.2}", q[1])])
                            .collect();
                        out.push(format!("{rel}\t{}", nums.join("\t")));
                    }
                    Some(out.join("\n"))
                })
                .filter(|s| !s.is_empty())
                .collect();
            std::fs::write(&a[2], rows.join("\n") + "\n").unwrap();
        }
        Some("probe") => {
            let engine = shotseer::faces::Engine::load().expect("no face detector");
            for (rel, p) in images(Path::new(&a[1]), None).into_iter().step_by(40).take(60) {
                let img = image::open(&p).unwrap().to_rgb8();
                let raw = engine.identity_faces(&img).unwrap_or_default();
                let desc: Vec<String> = raw
                    .iter()
                    .map(|f| {
                        let p = f.pts5.unwrap();
                        let (ex, ey) = (p[1][0] - p[0][0], p[1][1] - p[0][1]);
                        let turn = ((p[2][0] - p[0][0]) * ex + (p[2][1] - p[0][1]) * ey) / (ex * ex + ey * ey);
                        format!(
                            "score {:.2} eye {:.0} turn {:.2} pts {:?}",
                            f.score,
                            (ex * ex + ey * ey).sqrt(),
                            turn,
                            p.map(|q| q.map(|v| v.round()))
                        )
                    })
                    .collect();
                if let Some(out) = arg(&a, "--save") {
                    for (k, f) in people::find(&engine, &img).unwrap_or_default().iter().enumerate() {
                        f.crop.save(Path::new(&out).join(format!("{}_{k}.png", rel.replace('/', "_")))).unwrap();
                    }
                }
                println!(
                    "{rel}: {} found, {} kept; {}",
                    raw.len(),
                    people::find(&engine, &img).map(|f| f.len()).unwrap_or(0),
                    desc.join(" | ")
                );
            }
        }
        Some("parity") => parity(Path::new(&a[1]), a.get(2).and_then(|n| n.parse().ok()).unwrap_or(500), &a),
        _ => eprintln!("usage: peopleeval embed|verify|cluster|parity … (see the file's header)"),
    }
}
