//! The cull's eye checks on a real day, before and after a change to the face rules:
//! `cargo run --release --example eyefocus -- <day folder> <old cull cache json> [crops dir]`.
//! "Before" is the verdicts from the old cache's measurements (a copy of the app's `cull-vN.json`,
//! made by the previous rules, judged with today's `cull::Options`), "after" the faces measured again
//! now; each shot whose eye verdict (focus missed the eyes, eyes closed) is set either way is listed
//! with its main faces' numbers, and its largest main face's head is saved to the crops folder to look
//! at. Reads the photos only;
//! `SHOTSEER_LOG=debug` adds each face's sunglasses and eye-focus numbers. Nothing is cached.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]
use shotseer::cull;
use std::path::PathBuf;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(&a[1]);
    let old = cull::Cache::load_from(std::path::Path::new(&a[2]));
    let crops = a.get(3).map(PathBuf::from);
    if std::env::var("SHOTSEER_LOG").as_deref() == Ok("debug") {
        tracing_subscriber::fmt().with_max_level(tracing::Level::DEBUG).with_writer(std::io::stderr).without_time().init();
    }
    let items = shotseer::browse::day_items(&dir);
    let mut groups: std::collections::BTreeMap<String, Vec<&shotseer::media::Item>> = Default::default();
    for i in items.iter().filter(|i| !i.kind.is_video()) {
        groups.entry(i.group.clone()).or_default().push(i);
    }
    let mut paths: Vec<PathBuf> = groups.values().filter_map(|f| cull::primary(f)).collect();
    paths.sort_by_key(|p| shotseer::media::Item::from_path(p).map(|i| i.taken));
    let engine = shotseer::faces::Engine::load().expect("a face engine");
    let keys: Vec<String> = paths.iter().map(|p| cull::key_of(p)).collect();
    let before: Vec<Option<cull::Signals>> = old.lookup(&keys);
    let after: Vec<Option<cull::Signals>> = paths
        .iter()
        .map(|p| {
            eprintln!("== {}", p.file_name().unwrap().to_string_lossy());
            cull::measure_with(p, Some(&engine))
        })
        .collect();
    let o = cull::Options::default();
    let rb = cull::analyse(&before, &o);
    let ra = cull::analyse(&after, &o);
    let eyes = |v: &cull::Verdict| -> Vec<String> {
        v.reasons
            .iter()
            .filter(|r| r.contains("not the eye") || r.contains("eyes closed"))
            .map(|r| r.split(':').next().unwrap().to_string())
            .collect()
    };
    let (mut nb, mut na, mut nbc, mut nac) = (0, 0, 0, 0);
    if let Some(c) = &crops {
        std::fs::create_dir_all(c).unwrap();
    }
    for (i, p) in paths.iter().enumerate() {
        let (b, f) = (eyes(&rb.verdicts[i]), eyes(&ra.verdicts[i]));
        nb += b.iter().filter(|r| r.contains("not the eye")).count();
        na += f.iter().filter(|r| r.contains("not the eye")).count();
        nbc += b.iter().filter(|r| r.contains("closed")).count();
        nac += f.iter().filter(|r| r.contains("closed")).count();
        if b.is_empty() && f.is_empty() {
            continue;
        }
        let name = p.file_stem().unwrap().to_string_lossy();
        let faces = |s: &Option<cull::Signals>| -> String {
            let Some(m) = s.as_ref().and_then(|s| cull::subjects(s, &o)) else { return "-".into() };
            m.faces
                .iter()
                .map(|f| {
                    let share = f.eye_sharpness.zip(f.head_sharpness).map(|(e, h)| format!("{:.0}%", 100.0 * e / h.max(1e-6)));
                    format!(
                        "h{:.2} eyes/head {} closed {} {}",
                        f.h,
                        share.unwrap_or("-".into()),
                        f.closed.map(|c| format!("{c:.2}")).unwrap_or("-".into()),
                        if f.eyewear { "SUNGLASSES" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
                .join(" | ")
        };
        println!("{name}\tbefore {b:?}\tafter {f:?}\n\t  before: {}\n\t  after:  {}", faces(&before[i]), faces(&after[i]));
        if let (Some(c), Some(m)) = (&crops, after[i].as_ref().and_then(|s| cull::subjects(s, &o))) {
            let Some(f) = m.faces.iter().max_by(|a, b| a.h.total_cmp(&b.h)) else { continue };
            let Some(img) = shotseer::preview::decode_at_least(p, 1024) else { continue };
            let (w, h) = (img.width() as f32, img.height() as f32);
            let (x0, y0) = (((f.x - f.w * 0.25) * w).max(0.0), ((f.y - f.h * 0.1) * h).max(0.0));
            let (cw, ch) = ((f.w * 1.5 * w).min(w - x0), (f.h * 1.2 * h).min(h - y0));
            let crop = image::imageops::crop_imm(&img, x0 as u32, y0 as u32, cw as u32, ch as u32).to_image();
            let tag = if f.eyewear { "-sunglasses" } else { "" };
            crop.save(c.join(format!("{name}{tag}.jpg"))).unwrap();
        }
    }
    println!("\n{} shots: 'focus missed the eyes' before {nb}, after {na}; 'eyes closed' before {nbc}, after {nac}", paths.len());
}
