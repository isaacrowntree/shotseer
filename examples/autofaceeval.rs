//! Stream AUTOFACE's measurement (docs/research/autoface.md): face keep-outs found automatically
//! against the owner's hand-checked ones, and the check gate, on a list of photos. Read only: it
//! renders and looks, never writes the library (caches only).
//!
//! `cargo run --release --example autofaceeval -- <list.txt> [out.tsv]`, one photo path per line.
//!
//! Per photo: the owner's keep-outs (ground truth, in the cropped output), those the cull's faces gave
//! the club look before (`suggest::face_keepouts`), those `develop::autoface` finds; a ground-truth
//! keep-out is found when a detected one's centre falls inside it or its centre inside the detected
//! one; a detected one matching none is a false positive. Then the check on the owner's edit (it
//! should pass) and on the edit with its keep-outs taken away (in memory: it should fail where Pop or
//! Sheen reach a face).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use siftshot::develop::grade::Ellipse;
use siftshot::develop::{autoface, keepout, suggest};
use std::path::{Path, PathBuf};

fn inside(e: &Ellipse, x: f32, y: f32, w: f32, h: f32) -> bool {
    let l = w.max(h);
    let (mut px, mut py) = ((x - e.cx) * w, (y - e.cy) * h);
    if e.angle != 0.0 {
        let (s, c) = e.angle.to_radians().sin_cos();
        (px, py) = (px * c + py * s, -px * s + py * c);
    }
    (px / (e.rx * l)).powi(2) + (py / (e.ry * l)).powi(2) <= 1.0
}

/// (found ground truths, false positives) of `det` against `gt` in a `w`×`h` output.
fn score(gt: &[Ellipse], det: &[Ellipse], w: f32, h: f32) -> (usize, usize, Vec<bool>) {
    let hit = |g: &Ellipse, d: &Ellipse| inside(g, d.cx, d.cy, w, h) || inside(d, g.cx, g.cy, w, h);
    let found: Vec<bool> = gt.iter().map(|g| det.iter().any(|d| hit(g, d))).collect();
    let fp = det.iter().filter(|d| !gt.iter().any(|g| hit(g, d))).count();
    (found.iter().filter(|f| **f).count(), fp, found)
}

type Faces = Vec<siftshot::faces::Face>;

/// Each photo's main faces (what the club look used) and all its faces, from the cull's cache.
fn old_faces(paths: &[PathBuf]) -> Vec<(Faces, Faces)> {
    let Some(engine) = siftshot::faces::Engine::load() else { return vec![(vec![], vec![]); paths.len()] };
    let mut cache = siftshot::cull::Cache::load();
    let sig = siftshot::cull::measure_all_with(paths, &mut cache, Some(&engine));
    cache.save();
    sig.into_iter()
        .map(|s| {
            let Some(s) = s else { return (vec![], vec![]) };
            let Some(set) = s.faces else { return (vec![], vec![]) };
            let main = siftshot::faces::main_faces(&set.faces, s.aspect);
            let m = if main.is_empty() { set.faces.clone() } else { main.into_iter().map(|i| set.faces[i].clone()).collect() };
            (m, set.faces)
        })
        .collect()
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let list = std::fs::read_to_string(args.get(1).expect("a list of photos"))?;
    let out = args.get(2).map(PathBuf::from);
    let files: Vec<PathBuf> =
        list.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| siftshot::develop::edit_key(Path::new(l))).collect();
    let engine = siftshot::faces::Engine::load();
    let old = old_faces(&files);
    let mut rows = vec!["photo\tgt\told_found\told_fp\tnew_found\tnew_fp\tmissed_new\tcheck_ok\tcheck_worst\tstripped_ok\tstripped_worst\tstripped_why\tempty_keepouts".to_string()];
    let (mut t_gt, mut t_of, mut t_ofp, mut t_nf, mut t_nfp, mut pass, mut n) = (0, 0, 0, 0, 0, 0, 0);
    for (f, (faces, all)) in files.iter().zip(&old) {
        let t0 = std::time::Instant::now();
        let mut edit = siftshot::develop::effective_edit(f);
        // AF_ONE_ELLIPSE=1: the mask's first ellipse only (DSC00975's hand fix taken away, in memory).
        if std::env::var("AF_ONE_ELLIPSE").is_ok()
            && let Some(m) = edit.mask.as_mut()
        {
            m.ellipses.truncate(1);
        }
        let Some(seen) = suggest::see_with(f, &edit, faces, 1024) else { continue };
        let (w, h) = (seen.image.width() as f32, seen.image.height() as f32);
        let aspect = siftshot::develop::subjects::aspect_of(f).unwrap_or(w / h);
        let gt = keepout::in_output(&edit, aspect);
        let old_k = suggest::face_keepouts(&seen.faces, seen.image.width(), seen.image.height());
        let Some(det) = autoface::detect(f, &edit, all, engine.as_ref()) else { continue };
        let new_k: Vec<Ellipse> = det.keepouts.iter().map(|k| keepout::to_output(k, edit.quarter, &edit.geometry_of(), aspect)).collect();
        let (of, ofp, _) = score(&gt, &old_k, w, h);
        let (nf, nfp, found) = score(&gt, &new_k, w, h);
        let missed: Vec<String> = gt.iter().zip(&found).filter(|(_, f)| !**f).map(|(g, _)| format!("({:.2},{:.2})", g.cx, g.cy)).collect();
        let fps: Vec<String> = new_k
            .iter()
            .filter(|d| !gt.iter().any(|g| inside(g, d.cx, d.cy, w, h) || inside(d, g.cx, g.cy, w, h)))
            .map(|d| format!("({:.2},{:.2})", d.cx, d.cy))
            .collect();
        let chk = autoface::check(f, &edit, &det);
        let mut stripped = edit.clone();
        if let Some(m) = stripped.mask.as_mut() {
            m.faces.clear();
            m.keepouts.clear();
        }
        let schk = if gt.is_empty() { None } else { autoface::check(f, &stripped, &det) };
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        if let Ok(dir) = std::env::var("AF_DEBUG") {
            let mut img = seen.image.clone();
            let (iw, ih) = (img.width() as f32, img.height() as f32);
            let mut ell = |e: &Ellipse, c: [u8; 3]| {
                let l = iw.max(ih);
                for k in 0..360 {
                    let t = (k as f32).to_radians();
                    let (px, py) = (e.rx * l * t.cos(), e.ry * l * t.sin());
                    let (s, co) = e.angle.to_radians().sin_cos();
                    let (x, y) = (e.cx * iw + px * co - py * s, e.cy * ih + px * s + py * co);
                    for d in 0..2 {
                        let (x, y) = (x as i64 + d, y as i64);
                        if x >= 0 && y >= 0 && (x as f32) < iw && (y as f32) < ih {
                            img.put_pixel(x as u32, y as u32, image::Rgb(c));
                        }
                    }
                }
            };
            for g in &gt {
                ell(g, [0, 255, 0]);
            }
            for d in &new_k {
                ell(d, [60, 120, 255]);
            }
            for hd in &det.heads {
                let c = if hd.kept { [60, 120, 255] } else { [255, 220, 0] };
                let e = Ellipse {
                    cx: hd.x + hd.w / 2.0,
                    cy: hd.y + hd.h / 2.0,
                    rx: hd.w * iw / iw.max(ih) / 2.0,
                    ry: hd.h * ih / iw.max(ih) / 2.0,
                    feather: 0.0,
                    angle: 0.0,
                };
                ell(&e, c);
            }
            if let Some(c) = &chk {
                for r in c.regions.iter().take(3) {
                    let e = Ellipse { cx: r.x, cy: r.y, rx: 0.01, ry: 0.01, feather: 0.0, angle: 0.0 };
                    ell(&e, [255, 0, 0]);
                }
            }
            let _ = std::fs::write(format!("{dir}/{name}.jpg"), siftshot::preview::encode_jpeg(&img, 85).unwrap());
            let heads: Vec<String> = det
                .heads
                .iter()
                .map(|h| {
                    format!(
                        "{:?}{} {:.2} ({:.2},{:.2}) w{:.2} p{:?} lit{:.2}",
                        h.by,
                        if h.kept { "*" } else { "" },
                        h.score,
                        h.x + h.w / 2.0,
                        h.y + h.h / 2.0,
                        h.w,
                        h.person.map(|p| (p * 100.0).round()),
                        h.lit
                    )
                })
                .collect();
            eprintln!("  heads: {heads:?}");
            if std::env::var("AF_RAW").is_ok() {
                let (sw, sh) = (det.seen.w as f32, det.seen.h as f32);
                for fc in &det.seen.faces {
                    eprintln!(
                        "  face {:.2} ({:.2},{:.2}) w{:.2}",
                        fc.score,
                        (fc.rect[0] + fc.rect[2] / 2.0) / sw,
                        (fc.rect[1] + fc.rect[3] / 2.0) / sh,
                        fc.rect[2] / sw
                    );
                }
                for b in &det.seen.bodies {
                    eprintln!(
                        "  body {:.2} ({:.2},{:.2},{:.2},{:.2})",
                        b.score,
                        b.rect[0] / sw,
                        b.rect[1] / sh,
                        b.rect[2] / sw,
                        b.rect[3] / sh
                    );
                }
                for p in &det.seen.poses {
                    let j: Vec<String> =
                        p.joints.iter().map(|j| format!("{}:{:.2}@({:.2},{:.2})", j.name, j.score, j.at[0] / sw, j.at[1] / sh)).collect();
                    eprintln!("  pose {:.2} {j:?}", p.score);
                }
            }
            if let Some(c) = &chk {
                let r: Vec<String> = c
                    .regions
                    .iter()
                    .take(4)
                    .map(|r| format!("{} {:.1} ({:.2},{:.2}) k{}", r.what, r.changed, r.x, r.y, r.kept_out))
                    .collect();
                eprintln!("  regions: {r:?}");
                let lift: Vec<String> =
                    c.regions.iter().filter(|r| r.what == "outside the lift").map(|r| format!("{:.0}", r.changed)).collect();
                eprintln!("  lift-out: {lift:?}");
            }
        }
        let (cok, cw) = chk.as_ref().map_or((true, 0.0), |c| (c.ok, c.worst));
        if cok {
            pass += 1;
        }
        n += 1;
        t_gt += gt.len();
        t_of += of;
        t_ofp += ofp;
        t_nf += nf;
        t_nfp += nfp;
        eprintln!(
            "{name}: gt {} old {of}/{ofp}fp new {nf}/{nfp}fp missed {missed:?} fp {fps:?} check {} {:.1}{} stripped {:?} ({:.1}s)",
            gt.len(),
            if cok { "ok" } else { "FAIL" },
            cw,
            chk.as_ref().and_then(|c| c.why.clone()).map(|w| format!(" [{w}]")).unwrap_or_default(),
            schk.as_ref().map(|c| (c.ok, (c.worst * 10.0).round() / 10.0)),
            t0.elapsed().as_secs_f32()
        );
        rows.push(format!(
            "{name}\t{}\t{of}\t{ofp}\t{nf}\t{nfp}\t{}\t{cok}\t{cw:.2}\t{}\t{}\t{}\t{}",
            gt.len(),
            missed.join(" "),
            schk.as_ref().is_none_or(|c| c.ok),
            schk.as_ref().map_or(0.0, |c| c.worst),
            schk.as_ref().and_then(|c| c.why.clone()).unwrap_or_default(),
            chk.as_ref().map_or(0, |c| c.empty_keepouts.len()),
        ));
    }
    eprintln!(
        "\n{n} photos, {t_gt} hand-checked keep-outs: before {t_of} found ({:.0}%), {t_ofp} false; after {t_nf} found ({:.0}%), {t_nfp} false; check passes {pass}/{n}",
        100.0 * t_of as f32 / t_gt.max(1) as f32,
        100.0 * t_nf as f32 / t_gt.max(1) as f32
    );
    if let Some(o) = out {
        std::fs::write(o, rows.join("\n") + "\n")?;
    }
    Ok(())
}
