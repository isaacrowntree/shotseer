//! Inputs for the GPU ⇄ Rust parity check of dust removal (`app/frontend/scripts/glparity.mjs`):
//! `cargo run --release --example dustparity -- <dir>` writes, per case, the upright source image,
//! the edit (spots in sensor coordinates, divide and heal), the photo's orientation and the Rust
//! renderer's output (`develop::spots` → `geometry` → `tone`, what exports use).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use siftshot::develop::{Edit, geometry, spots, tone};
use siftshot::dust::remove::find_heal;
use siftshot::dust::synth::{Truth, scene};
use siftshot::dust::{Spot, to_upright};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: dustparity <dir>"));
    let (w, h) = (900u32, 600u32);
    let truth = [
        Truth { x: 150.0, y: 100.0, r: 3.0, depth: 0.25, hard: 1.0 },
        Truth { x: 420.0, y: 160.0, r: 9.0, depth: 0.08, hard: 1.0 },
        Truth { x: 700.0, y: 120.0, r: 20.0, depth: 0.04, hard: 1.0 },
        Truth { x: 300.0, y: 230.0, r: 6.0, depth: 0.9, hard: 2.0 },
        Truth { x: 600.0, y: 420.0, r: 5.0, depth: 0.3, hard: 1.0 },
    ];
    let dusty = scene(w, h, 9, &truth, 0.55);
    let long = w.max(h) as f32;
    let mut sp: Vec<Spot> = truth
        .iter()
        .map(|t| Spot { x: t.x / w as f32, y: t.y / h as f32, r: t.r / long, hard: t.hard, depth: t.depth, heal: None, auto: true })
        .collect();
    let all = sp.clone();
    for s in sp.iter_mut().filter(|s| s.depth >= 0.5) {
        s.heal = find_heal(&dusty, s, &all);
    }
    let cases: [(&str, u16, Edit, f32, f32, f32); 3] = [
        // name, orientation, edit (besides spots), limits: mean, spot mean, spot max (8-bit levels).
        ("a-spots-only", 1, Edit::default(), 0.6, 0.6, 3.0),
        ("b-portrait", 6, Edit::default(), 0.6, 0.6, 3.0),
        ("c-straightened-toned", 1, Edit { angle: -3.0, exposure: 0.4, contrast: 15.0, ..Default::default() }, 2.0, 2.0, 12.0),
    ];
    for (name, o, base, l_mean, l_spot_mean, l_spot_max) in cases {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        let e = Edit { spots: sp.clone(), ..base };
        let src = siftshot::preview::orient(dusty.clone(), o);
        src.save(d.join("src.png")).unwrap();
        let mut img = src.clone();
        spots(&mut img, &e, o);
        let mut out = geometry(&img, &e);
        tone(&mut out, &e);
        out.save(d.join("rust.png")).unwrap();
        std::fs::write(d.join("edit.json"), serde_json::to_string(&e).unwrap()).unwrap();
        // Spot areas in output pixels (exact only without geometry; with it, a generous radius).
        let (uw, uh) = (src.width() as f32, src.height() as f32);
        let spots_px: Vec<[f32; 3]> = if e.angle == 0.0 && e.crop.is_none() {
            truth
                .iter()
                .map(|t| {
                    let (ux, uy) = to_upright(t.x / w as f32, t.y / h as f32, o);
                    [ux * uw, uy * uh, 3.0 * t.r]
                })
                .collect()
        } else {
            vec![]
        };
        let meta = serde_json::json!({ "orientation": o, "spots_px": spots_px,
            "limits": { "mean": l_mean, "spotMean": l_spot_mean, "spotMax": l_spot_max } });
        std::fs::write(d.join("case.json"), meta.to_string()).unwrap();
        println!("{}", d.display());
    }
}
