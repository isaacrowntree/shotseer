//! Contact sheet of dust removal on synthetic photos, for review by eye:
//! `cargo run --release --example dustsheet -- <dir>` writes `<dir>/index.html` and one PNG per case:
//! dusty | removed | truth (no dust) | error ×8 (grey = none) | the "Visualize spots" view of the
//! dusty and removed crops (ratio to the surroundings, ×8 contrast), each crop enlarged 4×, with
//! the residual numbers (8-bit levels) beside them.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use image::{Rgb, RgbImage};
use shotseer::dust::remove::{HEAL_FROM, apply, find_heal};
use shotseer::dust::report::{row, viz};
use shotseer::dust::synth::{Truth, residual, scene};
use shotseer::dust::{Shot, Spot, analyse, fix};

const W: u32 = 900;
const H: u32 = 600;

fn crop(img: &RgbImage, t: &Truth, half: u32) -> RgbImage {
    let x0 = (t.x as i64 - half as i64).clamp(0, (img.width() - 2 * half) as i64) as u32;
    let y0 = (t.y as i64 - half as i64).clamp(0, (img.height() - 2 * half) as i64) as u32;
    image::imageops::crop_imm(img, x0, y0, 2 * half, 2 * half).to_image()
}

struct Case {
    name: String,
    note: String,
    dusty: RgbImage,
    clean: RgbImage,
    fixed: RgbImage,
    truth: Vec<Truth>,
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: dustsheet <dir>"));
    std::fs::create_dir_all(&dir).unwrap();
    let t = |x, y, r, depth, hard| Truth { x, y, r, depth, hard };
    let mut cases: Vec<Case> = vec![];
    let long = W.max(H) as f32;
    let exact = |s: &[Truth]| -> Vec<Spot> {
        s.iter()
            .map(|t| Spot { x: t.x / W as f32, y: t.y / H as f32, r: t.r / long, hard: t.hard, depth: t.depth, heal: None, auto: true })
            .collect()
    };

    // 1. Division with the true profile: sky gradient (small deep, wide faint, hard disc) and texture.
    let s1 = vec![
        t(150.0, 100.0, 3.0, 0.25, 1.0),
        t(420.0, 160.0, 9.0, 0.08, 1.0),
        t(700.0, 120.0, 22.0, 0.04, 1.0),
        t(560.0, 220.0, 5.0, 0.35, 2.0),
        t(300.0, 420.0, 6.0, 0.3, 1.0),
    ];
    let (dusty, clean) = (scene(W, H, 21, &s1, 0.55), scene(W, H, 21, &[], 0.55));
    let mut fixed = dusty.clone();
    apply(&mut fixed, &exact(&s1), 1);
    cases.push(Case { name: "divide-true".into(), note: "Divided out with the true profile".into(), dusty, clean, fixed, truth: s1 });

    // 2. The whole path: specks found by stacking 12 photos, re-measured in a 13th, divided out.
    let s2 = vec![
        t(150.3, 100.2, 3.0, 0.25, 1.0),
        t(420.6, 160.1, 6.0, 0.08, 1.0),
        t(700.2, 90.7, 12.0, 0.04, 1.0),
        t(300.0, 230.4, 2.0, 0.15, 1.0),
        t(790.4, 150.0, 18.0, 0.03, 1.0),
    ];
    let specks = analyse(12, |i| {
        Some(Shot {
            name: format!("p{i}"),
            img: scene(W, H, i as u64 + 300, &s2, 0.55),
            orientation: if i % 3 == 0 { 6 } else { 1 },
            fnumber: Some(11.0),
            taken: Some(i as i64 * 60),
        })
    });
    let (dusty, clean) = (scene(W, H, 77, &s2, 0.55), scene(W, H, 77, &[], 0.55));
    let shot = Shot { name: "x".into(), img: dusty.clone(), orientation: 1, fnumber: Some(11.0), taken: None };
    let spots = fix::spots_for(&shot, &specks);
    let mut fixed = dusty.clone();
    apply(&mut fixed, &spots, 1);
    cases.push(Case {
        name: "detected".into(),
        note: format!("Found by the day's stack ({} specks), measured again in this photo, divided out", specks.len()),
        dusty,
        clean,
        fixed,
        truth: s2,
    });

    // 3. Opaque specks: healed from a matched patch (sky gradient and texture).
    let s3 = vec![
        t(200.0, 100.0, 6.0, 0.95, 2.0),
        t(470.0, 160.0, 4.0, 0.7, 1.0),
        t(650.0, 230.0, 8.0, 0.9, 3.0),
        t(380.0, 420.0, 5.0, 0.9, 2.0),
    ];
    let (dusty, clean) = (scene(W, H, 5, &s3, 0.55), scene(W, H, 5, &[], 0.55));
    let mut sp = exact(&s3);
    let all = sp.clone();
    for s in sp.iter_mut().filter(|s| s.depth >= HEAL_FROM) {
        s.heal = find_heal(&dusty, s, &all);
    }
    let mut fixed = dusty.clone();
    apply(&mut fixed, &sp, 1);
    cases.push(Case {
        name: "heal".into(),
        note: "Opaque specks: core healed from a matched, gain-corrected patch".into(),
        dusty,
        clean,
        fixed,
        truth: s3,
    });

    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>Dust removal sheet</title><style>body{font:14px system-ui;background:#16161a;color:#ddd;margin:24px}img{image-rendering:pixelated;display:block;margin:6px 0 18px}td,th{padding:2px 10px;text-align:right}h2{margin-top:32px}</style>\n<h1>Dust removal: synthetic sheet</h1><p>Each row: dusty · removed · truth · error ×8 (grey = none) · visualize (dusty) · visualize (removed). Crops 4×. Residuals in 8-bit levels (green); the sky's own noise is ~1.3.</p>\n",
    );
    for c in &cases {
        html.push_str(&format!("<h2>{}</h2>\n<table><tr><th>speck r px</th><th>depth</th><th>core bias before → after</th><th>ring bias before → after</th><th>core rms after</th></tr>\n", c.note));
        for (k, tr) in c.truth.iter().enumerate() {
            let half = ((4.0 * tr.r).ceil() as u32).max(16);
            let (a, b, cl) = (crop(&c.dusty, tr, half), crop(&c.fixed, tr, half), crop(&c.clean, tr, half));
            let err = RgbImage::from_fn(a.width(), a.height(), |x, y| {
                let e = (128.0 + 8.0 * (b.get_pixel(x, y)[1] as f32 - cl.get_pixel(x, y)[1] as f32)).clamp(0.0, 255.0) as u8;
                Rgb([e, e, e])
            });
            let scale = (256 / a.width()).max(2);
            let img = row(&[a.clone(), b.clone(), cl, err, viz(&a), viz(&b)], scale);
            let f = format!("{}-{k}.png", c.name);
            img.save(dir.join(&f)).unwrap();
            let (rb, ra) = (residual(&c.clean, &c.dusty, tr), residual(&c.clean, &c.fixed, tr));
            html.push_str(&format!(
                "<tr><td>{:.1}</td><td>{:.0} %</td><td>{:.2} → {:.2}</td><td>{:.2} → {:.2}</td><td>{:.2}</td></tr><tr><td colspan=5><img src=\"{f}\"></td></tr>\n",
                tr.r,
                tr.depth * 100.0,
                rb.core_bias,
                ra.core_bias,
                rb.ring_bias,
                ra.ring_bias,
                ra.core_rms
            ));
        }
        html.push_str("</table>\n");
    }
    std::fs::write(dir.join("index.html"), html).unwrap();
    println!("{}", dir.join("index.html").display());
}
